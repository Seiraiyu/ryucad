//! The gate's Altium migration (design 1145, plan 11.F): the writes
//! agent round `gate-altium-3` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes and dry runs left out, every ID the round was answered pinned
//! with `--id`, routed tracks and vias renamed to the IDs their pinned
//! `--id` gives, the import's source as `{source}`). Replayed into an
//! empty project with `{source}` the fetched gbpp
//! (`tests/import/pinned.txt`), the import checks clean, C8 is 0805,
//! `board drc` finds no error (waivers only the import's own, `board waive
//! --from-import`, ryueda 22.C) and the fabrication package exports
//! (`import_corpus.rs`, `the_gate_rounds_replay`). Change it by running a
//! round again, not by hand.

#![allow(dead_code)]

/// The round's writes, in the order it gave them.
pub fn script() -> Vec<Vec<String>> {
    let commands: &[&[&str]] = &[
        &["import", "design", "{source}/gbpp.PrjPcb"],
        &[
            "libcomp",
            "edit",
            "marsh_cap_1uf",
            "--footprint",
            "main_capc0805_2012_130_n",
            "--footprint",
            "main_capc0603_1608_100_n",
        ],
        &[
            "board",
            "swap",
            "igjunmnsfi",
            "C8",
            "--footprint",
            "main_capc0805_2012_130_n",
        ],
        &["board", "unroute", "igjunmnsfi", "C8"],
        &["board", "track", "delete", "igjunmnsfi", "avj4s7jh7r"],
        &[
            "board",
            "route",
            "igjunmnsfi",
            "--from",
            "via/rytwthnek7",
            "--to",
            "C8/2",
            "--layer",
            "top",
            "--width",
            "0.2032mm",
            "--id",
            "r1",
        ],
        &[
            "board",
            "waive",
            "igjunmnsfi",
            "--from-import",
            "gbpp",
            "--code",
            "drc_clearance",
            "--code",
            "drc_edge_clearance",
            "--code",
            "drc_mask_clearance",
        ],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}
