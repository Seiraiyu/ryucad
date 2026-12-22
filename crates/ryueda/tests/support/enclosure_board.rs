//! The buck fitted to its enclosure (design 1037, plan 9.D): the board
//! writes agent round `enclosure-1` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes left out, every ID the round was answered pinned with `--id`).
//! Replayed after `buck::script()`, `buck_parts::script()`,
//! `buck_bodies::footprints()` and `buck_board::script()`, with `{envelope}`
//! naming `tests/data/envelope/enclosure.envelope.json`, the board has
//! the enclosure's outline, holes and lid keepout, DRC clean with no
//! waiver. Change it by running a round again, not by hand. 16.B's silk
//! checks moved three designators by DRC's own fixes, at the end.

#![allow(dead_code)]

/// The buck's board, which the round fitted.
pub use super::buck_board::BOARD;

/// The board's commands, in the order the round gave them.
pub fn script() -> Vec<Vec<String>> {
    let commands: &[&[&str]] = &[
        &["board", "envelope", "apply", "buck", "{envelope}"],
        &[
            "board",
            "place",
            "buck",
            "--ops",
            "[{\"ref\":\"TP3\",\"at\":[\"6.5mm\",\"2.5mm\"]},{\"ref\":\"J5\",\"at\":[\"2mm\",\"8.4mm\"],\"fields\":{\"reference\":{\"at\":[\"2mm\",\"-1.3mm\"]}}},{\"ref\":\"J4\",\"at\":[\"30.8mm\",\"7.5mm\"]},{\"ref\":\"D1\",\"at\":[\"15.5mm\",\"17.2mm\"],\"rotation\":\"180\"}]",
            // 16.B: C9's designator sits on J4/1 until the moves at the end (silk_over_pad)
            "--allow-errors",
        ],
        &[
            "board",
            "track",
            "edit",
            "buck",
            "yimbvohl26",
            "--path",
            "10.05mm,8.2mm",
            "9.1mm,7.25mm",
            "3.4mm,7.25mm",
            "J5/2",
        ],
        &[
            "board",
            "pour",
            "edit",
            "buck",
            "ph_top",
            "--contour",
            "{\"start\":[\"14.3mm\",\"11.7mm\"],\"edges\":[{\"type\":\"line\",\"to\":[\"15.7mm\",\"11.7mm\"]},{\"type\":\"line\",\"to\":[\"15.7mm\",\"10.45mm\"]},{\"type\":\"line\",\"to\":[\"21.8mm\",\"10.45mm\"]},{\"type\":\"line\",\"to\":[\"21.8mm\",\"15.4mm\"]},{\"type\":\"line\",\"to\":[\"18.9mm\",\"15.4mm\"]},{\"type\":\"line\",\"to\":[\"18.9mm\",\"18.6mm\"]},{\"type\":\"line\",\"to\":[\"16.1mm\",\"18.6mm\"]},{\"type\":\"line\",\"to\":[\"16.1mm\",\"15.4mm\"]},{\"type\":\"line\",\"to\":[\"15mm\",\"15.4mm\"]},{\"type\":\"line\",\"to\":[\"15mm\",\"13.1mm\"]},{\"type\":\"line\",\"to\":[\"14.3mm\",\"13.1mm\"]},{\"type\":\"line\",\"to\":[\"14.3mm\",\"11.7mm\"]}]}",
        ],
        &[
            "board",
            "via",
            "move",
            "buck",
            "2gpn6wvatz",
            "--to",
            "8.6mm,2.5mm",
        ],
        // 15.A: J5/1 near track yimbvohl26 until it is rerouted (drc_clearance)
        &[
            "board",
            "place",
            "buck",
            "--ops",
            "[{\"ref\":\"J5\",\"at\":[\"2mm\",\"7.5mm\"],\"rotation\":\"90\",\"fields\":{\"reference\":{\"at\":[\"1.5mm\",\"-1.27mm\"],\"rotation\":\"270\"}}},{\"ref\":\"TP3\",\"fields\":{\"reference\":{\"at\":[\"0mm\",\"-1.5mm\"]}}}]",
            "--allow-errors",
        ],
        &[
            "board",
            "track",
            "edit",
            "buck",
            "yimbvohl26",
            "--path",
            "10.05mm,8.2mm",
            "9.35mm,7.5mm",
            "J5/2",
            // A write that adds a DRC error a later one settles (#1565).
            "--allow-errors",
        ],
        &[
            "board",
            "track",
            "edit",
            "buck",
            "yimbvohl26",
            "--path",
            "10.05mm,8.2mm",
            "9.1mm,7.25mm",
            "5.2mm,7.25mm",
            "J5/2",
        ],
        // 16.D: C8's and C9's ground vias, in their pads since 16.D's
        // smd_to_plane, go 0.5 mm down with them: deleted before the move
        // (a via across a pad is refused even with --allow-errors) and
        // added again, with their IDs, at the pads' new centres after it.
        &["board", "via", "delete", "buck", "c8padvia", "c9padvia"],
        &[
            "board",
            "place",
            "buck",
            "--ops",
            "[{\"ref\":\"C8\",\"at\":[\"27.6mm\",\"11.5mm\"]},{\"ref\":\"C9\",\"at\":[\"30mm\",\"11.5mm\"]},{\"ref\":\"J4\",\"at\":[\"30.6mm\",\"7.75mm\"]}]",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "27.6,12.975",
            "--id",
            "c8padvia",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "30,12.975",
            "--id",
            "c9padvia",
        ],
        // 16.B: the designators the round left under parts or on their own
        // pads, each moved to the first of DRC's fixes.
        &[
            "board",
            "place",
            "buck",
            "C3",
            "--ref-at",
            "-2.900001,2.837501",
            "--ref-rotation",
            "90",
        ],
        &[
            "board",
            "place",
            "buck",
            "C9",
            "--ref-at",
            "2.975001,-2.512501",
            "--ref-rotation",
            "90",
        ],
        &[
            "board",
            "place",
            "buck",
            "J5",
            "--ref-at",
            "1.775,-1.27",
            "--ref-rotation",
            "270",
        ],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}
