//! The frame clock (#1507, design 1384): where each frame of the window
//! goes, by named phases, so that a slow frame can say where it went
//! (`ui::exits` writes the line) and a stuck one which phase it is in
//! (the heartbeat). Pure: std only, no egui, so `core` can time itself.
//!
//! Time is exclusive: a phase entered inside another stops the outer
//! one's clock until it leaves, so `View::picker` rebuilt lazily inside
//! the hover's pick is charged to `picker`, not twice. Reports group a
//! phase under its parent in [`PHASES`].

/// Every phase a frame is timed in, and the phase it is reported under.
/// Tiles are phases by their id (`core::layout::TILES`); the viewport's
/// own steps are under it.
pub const PHASES: &[(&str, Option<&str>)] = &[
    ("pump", None),
    ("decode", Some("pump")),
    ("tick", None),
    ("bars", None),
    ("viewport", None),
    ("picker", Some("viewport")),
    ("framing", Some("viewport")),
    ("hover", Some("viewport")),
    ("levels", Some("viewport")),
    ("uploads", Some("viewport")),
    ("render", Some("viewport")),
    ("tree", None),
    ("properties", None),
    ("parameters", None),
    ("part", None),
    ("conflicts", None),
    ("changes", None),
    ("activity", None),
    ("history", None),
    ("releases", None),
    ("branches", None),
    ("bom", None),
    ("deps", None),
    ("shortcuts", None),
    ("section", None),
    ("explode", None),
    ("motion", None),
    ("equations", None),
    ("annotations", None),
    ("drawings", None),
    ("measures", None),
    ("assumptions", None),
    ("dialogs", None),
];

/// A phase's place in [`PHASES`].
pub fn index(name: &str) -> Option<usize> {
    PHASES.iter().position(|(n, _)| *n == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tile_is_a_phase_and_every_parent_is_one() {
        for (tile, _) in crate::core::layout::TILES {
            assert!(index(tile).is_some(), "{tile} is no phase");
        }
        for (name, parent) in PHASES {
            if let Some(p) = parent {
                assert!(index(p).is_some(), "{name}'s parent {p} is no phase");
                assert!(
                    PHASES[index(p).unwrap()].1.is_none(),
                    "{p} is nested itself"
                );
            }
        }
        let mut names: Vec<&str> = PHASES.iter().map(|(n, _)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PHASES.len(), "a phase is named twice");
    }
}
