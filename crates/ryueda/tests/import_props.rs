//! A board through its own IPC-2581 and back (ryueda 11.E, design 1145's
//! model round trip): a seeded board of stage 7's generator (parts on
//! both sides, vias, 2 to 6 copper layers) exported by ryueda as
//! IPC-2581 and imported again gives the same placements, the same pin
//! partition and the same copper; one thread and eight import it to the
//! same files.

#[path = "support/board_gen.rs"]
mod board_gen;

use assert_cmd::Command;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn ryueda(dir: &Path, threads: usize, args: &[&str]) -> Value {
    let out = Command::cargo_bin("ryueda")
        .unwrap()
        .current_dir(dir)
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "props")
        .env("RAYON_NUM_THREADS", threads.to_string())
        .args(args)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{args:?}: {}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

fn git_init(dir: &Path) {
    assert!(
        ryu_git::git_env::isolated()
            .args(["init", "-q"])
            .arg(dir)
            .status()
            .unwrap()
            .success()
    );
}

/// What a project's one board holds, by designator: places, sides and
/// turns; the pin partition; straight copper segments (layer, width,
/// ends); vias (place, drill, diameter).
#[derive(Debug, PartialEq)]
struct Summary {
    places: BTreeMap<String, ([i64; 2], bool, i64)>,
    partition: BTreeSet<BTreeSet<String>>,
    segments: BTreeMap<(String, i64, [[i64; 2]; 2]), usize>,
    vias: BTreeSet<([i64; 2], i64, i64)>,
}

fn summary(dir: &Path) -> Summary {
    let p = ryueda::project::Project::load(dir).unwrap();
    let (_, b) = p.boards.iter().next().expect("a board");
    let board = b.board.item.as_ref().unwrap();
    let (_, occs) = ryueda::board::occ::occurrences(&p, &board.design).unwrap();
    let refdes: BTreeMap<&str, String> = occs
        .iter()
        .map(|o| (o.reference.as_str(), o.refdes.clone().unwrap_or_default()))
        .collect();
    let mut places = BTreeMap::new();
    for (occ, pl) in &b.placements {
        let pl = pl.item.as_ref().unwrap();
        places.insert(
            refdes[occ.as_str()].clone(),
            (
                pl.at,
                pl.side.is_top(),
                pl.rotation_mdeg.rem_euclid(360_000),
            ),
        );
    }
    let mut nets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for o in &occs {
        for (pad, net) in &o.nets {
            nets.entry(net.clone())
                .or_default()
                .insert(format!("{}.{pad}", o.refdes.clone().unwrap_or_default()));
        }
    }
    let mut segments = BTreeMap::new();
    for t in b.tracks.values() {
        let t = t.item.as_ref().unwrap();
        for w in t.points.windows(2) {
            let mut ends = [w[0], w[1]];
            ends.sort();
            *segments
                .entry((t.layer.short(), t.width_nm, ends))
                .or_insert(0) += 1;
        }
    }
    let vias = b
        .vias
        .values()
        .map(|v| {
            let v = v.item.as_ref().unwrap();
            (v.at, v.drill_nm, v.diameter_nm)
        })
        .collect();
    Summary {
        places,
        partition: nets.into_values().filter(|n| n.len() > 1).collect(),
        segments,
        vias,
    }
}

/// Every file under `root` but `.git`, by its path, as bytes' hashes.
fn files(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let path = e.unwrap().path();
            let rel = ryueda::source::relative(root, &path);
            if rel.starts_with(".git") || rel == "ryueda.json" {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else {
                out.insert(
                    rel,
                    blake3::hash(&std::fs::read(&path).unwrap())
                        .to_hex()
                        .to_string(),
                );
            }
        }
    }
    out
}

/// `xml` imported into a new project on `threads` threads: its folder.
fn imported(at: &Path, xml: &Path, threads: usize) -> PathBuf {
    let root = at.join(format!("import-{threads}"));
    std::fs::create_dir_all(&root).unwrap();
    git_init(&root);
    ryueda(&root, threads, &["init"]);
    ryueda(&root, threads, &["import", "design", xml.to_str().unwrap()]);
    root
}

#[test]
fn a_board_exported_as_ipc2581_imports_as_itself() {
    let seeds: u64 = std::env::var("RYUEDA_PROPS_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    for seed in 0..seeds {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        std::fs::create_dir_all(&board).unwrap();
        let spec = board_gen::Spec {
            bottom_every: 3,
            ..board_gen::seeded_multilayer(seed)
        };
        board_gen::write(&board, &spec);
        git_init(&board);
        ryueda(
            &board,
            1,
            &[
                "board",
                "export",
                "main",
                "--out",
                "x",
                "--format",
                "ipc2581",
                "--time-stamp",
                "2026-12-07T00:00:00Z",
            ],
        );
        let xml = std::fs::read_dir(board.join("x"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "xml"))
            .expect("the IPC-2581 file");
        let want = summary(&board);
        let one = imported(dir.path(), &xml, 1);
        let got = summary(&one);
        assert_eq!(got.places, want.places, "seed {seed}: placements");
        assert_eq!(got.partition, want.partition, "seed {seed}: connectivity");
        assert_eq!(got.segments, want.segments, "seed {seed}: tracks");
        assert_eq!(got.vias, want.vias, "seed {seed}: vias");
        let eight = imported(dir.path(), &xml, 8);
        let (a, b) = (files(&one), files(&eight));
        assert_eq!(a, b, "seed {seed}: one thread and eight");
    }
}
