//! The gate's KiCad migration (design 1145, plan 11.F): the writes
//! agent round `gate-kicad-1` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes and dry runs left out, every ID the round was answered pinned
//! with `--id`, routed tracks and vias renamed to the IDs their pinned
//! `--id` gives, the import's source as `{source}`). Replayed into an
//! empty project with `{source}` the fetched GB-CART256K-A
//! (`tests/import/pinned.txt`), the import checks clean, C4 is 0805,
//! `board drc` finds no error and the fabrication package exports
//! (`import_corpus.rs`, `the_gate_rounds_replay`). Change it by running a
//! round again, not by hand. The one exception (ryueda 23.B, #1795): the
//! C4 swap was moved after C4's move, because 15.A's guard refuses the
//! swap's interim courtyard overlap with U3; and the last write waives
//! the source's own `silk_over_pad` findings, which 16.B's silk rules
//! found after the round. The end state is the round's.

#![allow(dead_code)]

/// The round's writes, in the order it gave them.
pub fn script() -> Vec<Vec<String>> {
    let commands: &[&[&str]] = &[
        &[
            "import",
            "design",
            "{source}/GB-CART256K-A.kicad_pro",
            "--progress",
        ],
        &[
            "libcomp",
            "create",
            "C 100nF 0805",
            "--id",
            "device_c_100nf_0805",
            "--symbol",
            "device_c",
            "--prefix",
            "C",
            "--value",
            "100nF",
            "--description",
            "Unpolarized capacitor",
            "--param",
            "ki_fp_filters=C_*",
            "--param",
            "ki_keywords=cap capacitor",
            "--footprint",
            "capacitor_smd_c_0805_2012metric",
            "--category",
            "capacitor",
        ],
        &[
            "board",
            "track",
            "delete",
            "yci26upqvz",
            "7rvhndre4m",
            "lay7a2gxk5",
            "ownerdahby",
            "lihiuxly6a",
            "cxavkqcsvv",
            "os4cuiehwi",
        ],
        &[
            "board",
            "place",
            "yci26upqvz",
            "C4",
            "--at",
            "85.9,-69.2",
            "--rotation",
            "180",
        ],
        &[
            "component",
            "edit",
            "pfymeqbm5o/2sckjpqcla",
            "--of",
            "device_c_100nf_0805",
        ],
        &[
            "board",
            "route",
            "yci26upqvz",
            "--net",
            "rail:i5wsvrhnoy",
            "--from",
            "C4/1",
            "--to",
            "U3/32",
            "--layer",
            "top",
            "--width",
            "0.32mm",
            "--id",
            "r1",
        ],
        &[
            "board",
            "route",
            "yci26upqvz",
            "--net",
            "rail:i5wsvrhnoy",
            "--from",
            "C4/1",
            "--to",
            "via/hbne7ggxsy",
            "--layer",
            "top",
            "--width",
            "0.32mm",
            "--id",
            "r2",
        ],
        &[
            "board",
            "route",
            "yci26upqvz",
            "--net",
            "rail:vutgvrxr72",
            "--from",
            "C4/2",
            "--to",
            "via/4idkfij4xe",
            "--layer",
            "top",
            "--width",
            "0.32mm",
            "--id",
            "r3",
        ],
        &[
            "board",
            "waive",
            "yci26upqvz",
            "--from-import",
            "gb-cart256k-a",
            "--code",
            "silk_over_pad",
        ],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}
