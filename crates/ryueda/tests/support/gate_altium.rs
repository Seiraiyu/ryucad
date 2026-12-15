//! The gate's Altium migration (design 1145, plan 11.F): the writes
//! agent round `gate-altium-2` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes and dry runs left out, every ID the round was answered pinned
//! with `--id`, routed tracks and vias renamed to the IDs their pinned
//! `--id` gives, the import's source as `{source}`). Replayed into an
//! empty project with `{source}` the fetched gbpp
//! (`tests/import/pinned.txt`), the import checks clean, C8 is 0805,
//! `board drc` finds no error and the fabrication package exports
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
            "main_capc0603_1608_100_n",
            "--footprint",
            "main_capc0805_2012_130_n",
        ],
        &[
            "component",
            "edit",
            "e4u5lq53hm/pdttheqlou",
            "--footprint",
            "main_capc0805_2012_130_n",
        ],
        &[
            "board",
            "place",
            "igjunmnsfi",
            "C8",
            "--at",
            "62.236,46.06",
            "--rotation",
            "0",
        ],
        &["board", "track", "delete", "igjunmnsfi", "avj4s7jh7r"],
        &[
            "board",
            "route",
            "igjunmnsfi",
            "--from",
            "C8/2",
            "--to",
            "via/rytwthnek7",
            "--layer",
            "top",
            "--width",
            "0.2032mm",
            "--id",
            "r1",
        ],
        &[
            "board",
            "route",
            "igjunmnsfi",
            "--from",
            "C8/1",
            "--to",
            "via/et772x7t6w",
            "--layer",
            "top",
            "--width",
            "0.2032mm",
            "--id",
            "r2",
        ],
        &[
            "board",
            "via",
            "move",
            "igjunmnsfi",
            "rnl2kbgwnb",
            "--to",
            "57.341882,39.221580",
        ],
        &[
            "board",
            "track",
            "drag",
            "igjunmnsfi",
            "7g32lrgqqt",
            "--by",
            "0.01mm,0.01mm",
        ],
        &[
            "board",
            "place",
            "igjunmnsfi",
            "P1",
            "--at",
            "48.236,46.06",
            "--rotation",
            "270",
        ],
        &[
            "board",
            "place",
            "igjunmnsfi",
            "P2",
            "--at",
            "65.236,40.98",
            "--rotation",
            "90",
        ],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}
