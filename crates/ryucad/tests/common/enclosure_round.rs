//! The enclosure round's ryucad writes (design 1037, plan 9.D): what
//! agent round `enclosure-1` gave ryucad's CLI, in order, as
//! `scripts/board-round/fixture.py --ryucad` took them from its call log
//! (undone writes left out, every feature's ID pinned). `{pcba}` names
//! the PCBA folder (`tests/data/pcba/enclosure`, which ryueda's golden
//! writes). Replayed on the corpus's `enclosure` by `common/enclosure.rs`.
//! Change it by running a round again, not by hand.

#![allow(dead_code)]

/// The round's `ryucad envelope` call, less its `--out`.
pub const ENVELOPE: &[&str] = &[
    "envelope",
    "blank",
    "--face",
    "blank/b/8bfe8c6498cd49d6f0ae152f3aee0e75",
    "--keepout",
    "lid:top@2mm",
];

/// The round's ryucad writes, in order.
pub fn script() -> Vec<Vec<String>> {
    let commands: &[&[&str]] = &[
        &["import", "{pcba}/buck.pcba.json"],
        &["feature", "delete", "enclosure", "board"],
        &[
            "feature",
            "add",
            "enclosure",
            "instance",
            "--id",
            "board",
            "--of",
            "buck",
            "--origin",
            "4mm,4mm,6mm",
            "--z",
            "0,0,1",
            "--x",
            "1,0,0",
            "--fixed",
            "true",
        ],
        &[
            "import",
            "{pcba}/buck.pcba.json",
            "--update",
            "imports/buck.pcba.json",
        ],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}
