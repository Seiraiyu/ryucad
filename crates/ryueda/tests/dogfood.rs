//! The dogfood board (ryueda 16.K, #1577): the 37 faults a script outside
//! ryueda once found on a board `board drc` called clean, each now a
//! finding, and the board mended by command.

#[path = "support/dogfood.rs"]
mod dogfood;
#[path = "support/dogfood_board.rs"]
mod dogfood_board;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

/// `ryueda args` in `dir`, on `threads` threads, through the project's
/// daemon or without one: its envelope.
fn envelope(dir: &Path, args: &[String], threads: usize, daemon: bool) -> Value {
    let mut cmd = Command::cargo_bin("ryueda").unwrap();
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(dir)
        .env("RAYON_NUM_THREADS", threads.to_string())
        .env("RYUEDA_ID_SEED", "dogfood")
        .env("RYUEDA_CONFIG_DIR", dir.join("../config"))
        .env("RYUEDA_CACHE_DIR", dir.join("../cache"))
        .env(ryueda_parts::kicad::INSTALLS_VAR, "");
    if !daemon {
        cmd.env("RYUEDA_NO_DAEMON", "1");
    }
    let out = cmd.args(args).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{args:?}: {out:?}"))
}

/// `ryueda args` through the daemon, which must succeed: its result.
fn ok(dir: &Path, args: &[&str]) -> Value {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let v = envelope(dir, &args, 8, true);
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// A project's folder, its daemon stopped when it goes.
struct Project(tempfile::TempDir);

impl Project {
    fn dir(&self) -> std::path::PathBuf {
        self.0.path().join("board")
    }

    /// A copy, its daemon its own.
    fn copied(&self) -> Project {
        let top = tempfile::tempdir().unwrap();
        copy(&self.dir(), &top.path().join("board"));
        Project(top)
    }

    fn stop(&self) {
        envelope(&self.dir(), &args("daemon stop"), 1, true);
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.stop()));
    }
}

/// The board with its faults, made once and copied.
fn faulted() -> Project {
    static MADE: OnceLock<Project> = OnceLock::new();
    let made = MADE.get_or_init(|| {
        let made = Project(tempfile::tempdir().unwrap());
        let dir = made.dir();
        std::fs::create_dir_all(&dir).unwrap();
        ok(&dir, &["init", "--no-agents-md"]);
        dogfood::made(&dir, |args| ok(&dir, args));
        // A static is never dropped.
        made.stop();
        made
    });
    made.copied()
}

/// The board mended by command, made once and copied. No command is
/// forced, and each designator goes where DRC's own first fix puts it.
fn repaired() -> Project {
    static MADE: OnceLock<Project> = OnceLock::new();
    let made = MADE.get_or_init(|| {
        let made = faulted();
        let dir = made.dir();
        let all = dogfood_board::repairs();
        let turn = |c: &Vec<String>| c[1] == "place";
        let from = all.iter().position(turn).unwrap();
        let to = all.iter().rposition(turn).unwrap() + 1;
        let batch = |script: &[Vec<String>]| {
            dogfood::batch(&dir, script, &[], |args| ok(&dir, args));
        };
        batch(&all[..from]);
        let d = drc(&dir, 8, true);
        for c in &all[from..to] {
            let fixes: Vec<&Value> = (d["findings"].as_array().unwrap().iter())
                .filter(|f| f["refs"][0] == json!(format!("lights:{}", c[3])))
                .filter_map(|f| f["details"]["fixes"][0].get("command"))
                .collect();
            let ours = json!(format!("ryueda {}", c.join(" ")));
            assert!(fixes.contains(&&ours), "{ours}: {fixes:?}");
        }
        batch(&all[from..]);
        made.stop();
        made
    });
    made.copied()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let (from, name) = (e.as_ref().unwrap().path(), e.unwrap().file_name());
        if from.is_dir() {
            copy(&from, &to.join(name));
        } else {
            std::fs::copy(from, to.join(name)).unwrap();
        }
    }
}

fn args(line: &str) -> Vec<String> {
    line.split(' ').map(str::to_owned).collect()
}

/// `board drc`'s report, whether it holds errors or not.
fn drc(dir: &Path, threads: usize, daemon: bool) -> Value {
    let v = envelope(dir, &args("board drc lights"), threads, daemon);
    match v["ok"] == true {
        true => v["result"].clone(),
        false => v["error"]["details"]["report"].clone(),
    }
}

/// The findings as `code: what`, sorted.
fn said(report: &Value) -> Vec<String> {
    let mut out: Vec<String> = (report["findings"].as_array().unwrap().iter())
        .map(|f| {
            let refs: Vec<&str> = (f["refs"].as_array().unwrap().iter())
                .map(|r| r.as_str().unwrap().rsplit(':').next().unwrap())
                .collect();
            format!("{}: {}", f["code"].as_str().unwrap(), refs.join(" "))
        })
        .collect();
    out.sort();
    out
}

/// Each fault of #1577's kinds and the finding that says it. The issues
/// give the total and the kinds, not a list: these are this board's.
const FAULTS: [&str; 37] = [
    // Vias touching a surface pad (#1564).
    "drc_via_in_pad: C1/1 via/v_c1",
    "drc_via_in_pad: C1/2 via/g_c1",
    "drc_via_in_pad: C2/2 via/g_c2",
    "drc_via_in_pad: C3/1 via/g_c3",
    "drc_via_in_pad: C3/2 via/v_c3",
    "drc_via_in_pad: C6/1 via/v_c6",
    "drc_via_in_pad: C6/2 via/g_c6",
    "drc_via_in_pad: C7/1 via/g_c7",
    // Vias within the board's 0.25 mm of one (#1564).
    "drc_same_net_spacing: C5/1 via/v_c5",
    "drc_same_net_spacing: C5/2 via/g_c5",
    "drc_same_net_spacing: R1/1 via/g_r1",
    "drc_same_net_spacing: U1/15 via/g_u1",
    "drc_same_net_spacing: U2/1 via/g_u2_1",
    "drc_same_net_spacing: U2/14 via/v_u2_14",
    "drc_same_net_spacing: U2/4 via/g_u2_4",
    "drc_same_net_spacing: U2/7 via/g_u2_7",
    "drc_same_net_spacing: U3/1 via/g_u3",
    // Designators on pads and vias, and upside down (#1175).
    "silk_over_pad: C3 C3/1",
    "silk_over_pad: R1 R1/1",
    "silk_over_via: R2 via/v_led15b",
    "silk_over_via: R3 via/v_led25b",
    "designator_unreadable: C6",
    "designator_unreadable: C7",
    "designator_unreadable: U1",
    // NRST between the LDO's pins (#1566).
    "drc_under_part: U3 track/nrstc",
    // LED1_5V over the 5 V and 3.3 V planes' split (#1570).
    "drc_reference_split: track/led15b",
    // A 45° stub from a pad's corner (#1569).
    "smd_entry: R2/2 track/out1",
    // What ten deleted vias left (#1568).
    "copper_antenna: track/a1#end",
    "copper_antenna: track/a2#end",
    "copper_antenna: track/a3#end",
    "copper_antenna: track/a4#end",
    "copper_antenna: track/a5#end",
    "copper_antenna: track/a6#end",
    "copper_antenna: track/a7#end",
    "copper_antenna: track/a8#end",
    "copper_antenna: track/a9#end",
    "copper_antenna: track/a10#end",
];

/// `board drc` gives the 37 faults and nothing else, the same bytes on one
/// thread and eight, in the process and through a daemon.
#[test]
fn the_dogfood_board_gives_its_37_faults() {
    let board = faulted();
    let dir = board.dir();
    let one = drc(&dir, 1, false);
    let mut want: Vec<&str> = FAULTS.to_vec();
    want.sort();
    assert_eq!(said(&one), want, "{one}");
    assert_eq!(drc(&dir, 8, false), one, "eight threads");
    assert_eq!(drc(&dir, 8, true), one, "a daemon");
}

/// Mended by command, none forced: no finding, no waiver, and lint's score
/// at least 80 (design 1360, question 1895).
#[test]
fn the_dogfood_board_repaired_is_clean() {
    let board = repaired();
    let d = drc(&board.dir(), 8, false);
    assert_eq!(said(&d), Vec::<String>::new());
    assert_eq!(d.get("waived"), None, "{d}");
    let v = envelope(&board.dir(), &args("board lint lights"), 8, false);
    let score = v["result"]["score"]["value"].as_i64().unwrap();
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for f in v["result"]["findings"].as_array().unwrap() {
        *by.entry(f["code"].as_str().unwrap()).or_default() += 1;
    }
    assert!(score >= 80, "{score}: {by:?}");
}

/// What `scripts/board-round/outside-check.py` says of `board scene`'s
/// shapes, as [`FAULTS`] is written.
fn outside(python: &str, dir: &Path) -> Vec<String> {
    let scene = envelope(dir, &args("board scene lights"), 8, false);
    let at = dir.join("../scene.json");
    // Its findings are left out, so nothing can be read from them.
    let mut shapes = scene["result"].clone();
    shapes["findings"] = json!([]);
    std::fs::write(&at, shapes.to_string()).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/board-round/outside-check.py");
    let out = std::process::Command::new(python)
        .arg("-I")
        .args([&script, &at])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        out.status.code(),
        Some(i32::from(!text.is_empty())),
        "{text}"
    );
    let mut said: Vec<String> = (text.lines())
        .map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            match w[0] {
                // Told from a near one by its finding alone.
                "via-pad" => format!("drc_via: {} {}", w[2], w[1]),
                "text-pad" => format!("silk_over_pad: {} {}", w[1], w[2]),
                "text-via" => format!("silk_over_via: {} {}", w[1], w[2]),
                "text-angle" => format!("designator_unreadable: {}", w[1]),
                "between-pins" => format!("drc_under_part: {} {}", w[2], w[1]),
                "over-split" => format!("drc_reference_split: {}", w[1]),
                "open-end" => format!("copper_antenna: {}#end", w[1]),
                "corner-entry" => format!("smd_entry: {} {}", w[2], w[1]),
                _ => panic!("{l}"),
            }
        })
        .collect();
    said.sort();
    said
}

/// The outside check finds the same 37 from the copper and silk alone, and
/// nothing on the mended board. Skipped without a Python to run it.
#[test]
fn the_outside_check_agrees() {
    let Some(python) = ["python3", "python"].into_iter().find(|p| {
        (std::process::Command::new(p).arg("--version").output()).is_ok_and(|o| o.status.success())
    }) else {
        eprintln!("skipped: no python3");
        return;
    };
    let mut want: Vec<String> = (FAULTS.iter())
        .map(|f| {
            f.replace("drc_via_in_pad", "drc_via")
                .replace("drc_same_net_spacing", "drc_via")
        })
        .collect();
    want.sort();
    assert_eq!(outside(python, &faulted().dir()), want);
    assert_eq!(outside(python, &repaired().dir()), Vec::<String>::new());
}

/// The dogfood round's project (`scripts/board-round/brief-dogfood.md`):
/// the design with no board, written into `RYUEDA_ROUND_OUT/dogfood`. Run
/// by hand: `RYUEDA_ROUND_OUT=<dir> cargo test -p ryueda --test dogfood --
/// --ignored round_project`.
#[test]
#[ignore]
fn round_project() {
    let out = std::env::var("RYUEDA_ROUND_OUT").expect("RYUEDA_ROUND_OUT names the folder");
    let made = Project(tempfile::tempdir().unwrap());
    let dir = made.dir();
    std::fs::create_dir_all(&dir).unwrap();
    ok(&dir, &["init"]);
    dogfood::footprint_files(&dir);
    dogfood::batch(&dir, &dogfood::script(), &[], |args| ok(&dir, args));
    made.stop();
    let to = Path::new(&out).join("dogfood");
    assert!(!to.exists(), "{} exists", to.display());
    copy(&dir, &to);
}
