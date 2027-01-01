//! Boards (design 732): `boards/<board>/board.json` and its placements,
//! loaded with the project, their shapes built through `ryu-board`, and
//! the `board.*` commands.

pub mod angle;
pub mod asks;
pub mod assembly;
pub mod clash;
pub mod cmd;
pub mod connect;
pub mod controlled;
pub mod courtyard;
pub mod cut;
pub mod describe;
pub mod dfa;
pub mod diff;
pub mod document;
pub mod drawcmd;
pub mod drawing;
pub mod drc;
pub mod ends;
pub mod envelope;
pub mod export;
pub mod fab;
pub mod facts;
pub mod fanoutcmd;
pub mod file;
pub mod graphic;
pub(crate) mod grid;
pub mod group;
pub mod ipc;
pub mod keepcmd;
pub mod keepout;
pub mod kept;
pub mod kinds;
pub mod lanecmd;
pub mod layout;
pub mod length;
pub mod lengthcmd;
pub mod lint;
pub mod live;
pub mod load;
pub mod mcad;
pub mod measure;
pub mod meshcache;
pub mod model3d;
pub mod near;
pub mod occ;
pub mod opening;
pub mod outline;
pub mod outlined;
pub mod pad;
pub mod pad_frame;
pub mod paircmd;
pub mod pairs;
pub mod pi;
pub mod picmd;
pub mod place;
pub mod pour;
pub mod pourcmd;
pub mod preset;
pub mod presetcmd;
pub mod redundant;
pub mod refsite;
pub mod render;
pub mod room;
pub mod roomcmd;
pub mod route;
pub mod routecmd;
pub mod routeworld;
pub mod rulecmd;
pub mod rules;
pub mod scene;
pub mod scopes;
pub mod select;
pub mod shapes;
pub(crate) mod silkguard;
pub mod sitecmd;
pub mod sliver;
pub mod smd;
pub mod stackup;
pub mod stackupcmd;
pub mod tally;
#[cfg(test)]
pub(crate) mod testing;
pub mod testpoint;
pub mod text;
pub mod topology;
pub mod tunecmd;
pub mod under;
pub mod unroute;
pub mod zclear;
pub mod zcmd;

pub use file::{
    BOARD_FILE, BOARD_KIND, BOARDS, FORMAT, HOLE_KIND, HOLES, PLACEMENT_KIND, PLACEMENTS,
    RULES_FILE, RULES_KIND, TRACK_KIND, TRACKS, VIA_KIND, VIAS,
};

/// The stem of a board's exported files: its name in lower case, every
/// run of characters but ASCII letters and digits one `-`, trimmed; its
/// ID when that leaves nothing, or when another board's name gives the
/// same stem (`others`), as `<stem>-<id>` (#1169).
pub fn file_stem(name: &str, id: &crate::id::Id, others: &[String]) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() {
        return id.to_string();
    }
    if others.contains(&s) {
        return format!("{s}-{id}");
    }
    s
}

/// The stems of the project's other boards' names, for [`file_stem`]
/// (a board whose file doesn't load counts by its ID).
pub fn other_stems(p: &crate::project::Project, id: &crate::id::Id) -> Vec<String> {
    p.boards
        .iter()
        .filter(|(o, _)| *o != id)
        .map(|(o, b)| {
            let name = cmd::board_of(b).map(|f| f.name.as_str()).unwrap_or("");
            file_stem(name, o, &[])
        })
        .collect()
}

/// Each track's, via's and pour's net by its owner reference
/// (`<board>:track/<id>` and so on), for the scene.
pub fn scene_nets(s: &shapes::BoardShapes) -> std::collections::HashMap<String, String> {
    use rayon::prelude::*;
    let board = &s.id;
    let tracks = s
        .tracks
        .par_iter()
        .map(|t| (format!("{board}:track/{}", t.id), t.net.clone()));
    let vias = s
        .vias
        .par_iter()
        .map(|v| (format!("{board}:via/{}", v.id), v.net.clone()));
    let pours = s
        .pours
        .par_iter()
        .map(|p| (format!("{board}:pour/{}", p.id), p.net.clone()));
    tracks.chain(vias).chain(pours).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boards_file_stem_is_its_name_made_safe() {
        let id = crate::id::Id::parse("mi637mewmf", "board").unwrap();
        assert_eq!(file_stem("buck", &id, &[]), "buck");
        assert_eq!(
            file_stem("Main board / rev A", &id, &[]),
            "main-board-rev-a"
        );
        assert_eq!(file_stem("   ", &id, &[]), "mi637mewmf");
        assert_eq!(file_stem("ÜBER", &id, &[]), "ber");
        // Two boards whose names come out alike are told apart by ID.
        assert_eq!(file_stem("Main", &id, &["main".into()]), "main-mi637mewmf");
    }
}
