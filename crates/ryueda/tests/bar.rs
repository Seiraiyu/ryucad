//! Design 157's bars, release only (its own step in full.yml): a design
//! of 10,000 component occurrences and about 20,000 nets loads, flattens
//! and runs ERC from nothing in under a second, and a write and the next
//! read through a warm daemon take under 50 ms. With `RYUEDA_BARS=1` the
//! bars are asserted as they are, else a time over ten times its bar is a
//! warning (a shared CI runner is no measuring instrument). Run with `--nocapture` to see the
//! times. Design 629's bars too: a 10,000-occurrence BOM through a warm
//! daemon in 50 ms, `release propose --all` of 10,000 library components
//! in 10 s, `release list` over them in 1 s, and where-used over 10
//! checkouts in 1 s. Design 732's bars: a generated board of 1,000 parts
//! and 2,000 tracks checked from nothing in 1 s, and a track write with
//! its DRC delta through a warm daemon in 250 ms (50 ms on the breakout).
//! Design 1145's Altium bars (ryueda 11.D): a generated project of 1,000
//! placed parts read and mapped in 5 s, the same model on one thread and
//! eight, and imported through a warm daemon in 10 s and updated after one
//! value changed in 2 s. Design 1144's testbench bars (ryueda 12.C): the
//! breakout's I²C transient, the Sallen-Key's AC sweep and a
//! 1,000-element RC ladder's transient, each through `sim run` on a warm
//! daemon, their bars set from a first measurement on a quiet machine.

#[path = "support/altium_project.rs"]
mod altium_project;
#[path = "support/board_gen.rs"]
mod board_gen;
#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/breakout_board.rs"]
mod breakout_board;
#[path = "support/breakout_sim.rs"]
mod breakout_sim;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_models.rs"]
mod buck_models;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/edif_gen.rs"]
mod edif_gen;
#[path = "support/ipc_gen.rs"]
mod ipc_gen;
#[path = "support/kicad_gen.rs"]
mod kicad_gen;
#[path = "support/parts.rs"]
mod parts;
#[path = "support/review_round.rs"]
mod review_round;
#[path = "support/rp2040.rs"]
mod rp2040;
#[path = "support/rp2040_board.rs"]
mod rp2040_board;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;
#[path = "support/rules.rs"]
mod rules;
#[path = "support/ryucad.rs"]
mod ryucad;
#[path = "support/sallen_key.rs"]
mod sallen_key;
#[path = "support/usb_si.rs"]
mod usb_si;

use assert_cmd::Command;
// `board_gen` includes the generated design; one copy of it serves both.
use board_gen::generated;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// A time against its bar. With `RYUEDA_BARS=1` (bars.yml) a miss fails;
/// else the bar is loose, mostly ten times over, and a miss is a warning on
/// the run, with the figure: full.yml's shared runners gate what these tests
/// check besides time, never the time (#2329, ryuplm-v0.2.3-pre.2's gate).
macro_rules! in_time {
    ($met:expr, $($says:tt)+) => {
        if let Some(line) = missed($met, strict(), &format!($($says)+)) {
            println!("{line}");
        }
    };
}

/// [`in_time`] on a given strictness: the line it prints, if any.
#[track_caller]
fn missed(met: bool, strict: bool, says: &str) -> Option<String> {
    if met {
        return None;
    }
    assert!(!strict, "{says}");
    let at = std::panic::Location::caller();
    let test = std::thread::current();
    let test = test.name().unwrap_or("a bar").to_owned();
    Some(warning(at.line(), &format!("{test}: {says}")))
}

/// A GitHub warning on this file's `line`. It starts a line of its own,
/// which a runner needs, and holds its text on that one.
fn warning(line: u32, says: &str) -> String {
    let says = says
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A");
    format!(
        "\n::warning file=crates/ryueda/tests/bar.rs,line={line},title=A time over its loose limit::{says}"
    )
}

#[test]
fn a_miss_fails_when_strict_and_warns_when_loose() {
    assert_eq!(missed(true, true, "20 ms"), None);
    assert_eq!(missed(true, false, "20 ms"), None);
    assert!(std::panic::catch_unwind(|| missed(false, true, "20 ms")).is_err());
    let line = missed(false, false, "20 ms,\n100% over").unwrap();
    assert!(line.starts_with("\n::warning file=crates/ryueda/tests/bar.rs,line="));
    assert!(
        line.ends_with("::a_miss_fails_when_strict_and_warns_when_loose: 20 ms,%0A100%25 over"),
        "{line}"
    );
}

/// The bar, or ten times it on a machine not set aside for measuring.
/// A bar the owner accepted as unmet (ryueda 7.E, option (a) of
/// 2026-11-28: the scale board's four and `Spec::bar()`'s track write): with `RYUEDA_BARS=1` a miss is printed with the issues
/// that track it, not failed; loose, it is asserted ten times over as
/// every bar is.
///
/// It returns the line to print, if any, and panics on a miss of the
/// loose bar.
fn accepted_of(got: Duration, want: Duration, issues: &str, strict: bool) -> Option<String> {
    if strict && got >= want {
        Some(format!(
            "  unmet, accepted in ryueda 7.E: {got:?} against {want:?} ({issues})"
        ))
    } else {
        assert!(got < bar_of(want, strict), "{got:?}");
        None
    }
}

fn bar(d: Duration) -> Duration {
    bar_of(d, strict())
}

/// `strict` with `RYUEDA_BARS=1`, else `loose`: a loose limit sized from
/// shared runners' recorded times where ten times the strict one isn't
/// enough for their variance (the strict limit is unchanged).
fn bar_or(strict_d: Duration, loose: Duration) -> Duration {
    if strict() { strict_d } else { loose }
}

/// Whether this machine is set aside for measuring (`RYUEDA_BARS=1`).
fn strict() -> bool {
    std::env::var("RYUEDA_BARS").is_ok_and(|v| v == "1")
}

/// The round a bar over several rounds is judged on: the worst, on a
/// machine set aside for measuring; else the median (#1200). On a shared
/// runner one round can wait on the machine rather than on ryueda: on
/// v0.10.0-pre.1's windows-latest one `refresh.scan` of an unchanged
/// project took about 500 ms, where a green run's 24 took 81 ms in all.
fn judged(rounds: &[Duration], strict: bool) -> Duration {
    let mut r = rounds.to_vec();
    r.sort();
    if strict {
        r[r.len() - 1]
    } else {
        r[r.len() / 2]
    }
}

/// A bar the owner accepted as unmet that a shared runner can't measure
/// either (#1200, #1191): a fill parallel over its tiles, whose time
/// follows the machine's cores (the scale board's in1 plane took 5.9 s
/// on a 4-core windows-latest). With `RYUEDA_BARS=1` it is [`accepted_of`];
/// else it is printed, not asserted.
#[track_caller]
fn recorded(got: Duration, want: Duration, issues: &str) {
    if let Some(line) = recorded_of(got, want, issues, strict()) {
        note(&line);
    }
}

/// Prints a line of [`recorded`]'s or [`held`]'s: loose, a miss, as
/// [`in_time`]'s warning.
#[track_caller]
fn note(line: &str) {
    if strict() {
        println!("{line}");
    } else if let Some(line) = missed(false, false, line.trim()) {
        println!("{line}");
    }
}

/// [`recorded`] on a given strictness: the line it prints, if any.
fn recorded_of(got: Duration, want: Duration, issues: &str, strict: bool) -> Option<String> {
    if strict {
        accepted_of(got, want, issues, true)
    } else if got >= bar_of(want, false) {
        Some(format!(
            "  recorded, not asserted off a quiet machine: {got:?} against {:?} ({issues})",
            bar_of(want, false)
        ))
    } else {
        None
    }
}

/// [`recorded`] over several rounds: the scale board's warm writes, whose
/// pour or plane refill is parallel over tiles and so follows the
/// runner's cores (#1200: the top track write's median was 3.91 s on a
/// 4-core windows-latest, 729 ms on cox-worker-3's 18), and the generated
/// board's track write (question 1428, design 1050). The worst round is
/// judged with `RYUEDA_BARS=1`; loose, the median, printed rather than
/// asserted.
#[track_caller]
fn recorded_over(rounds: &[Duration], want: Duration, issues: &str) {
    if let Some(line) = recorded_over_of(rounds, want, issues, strict()) {
        note(&line);
    }
}

/// [`recorded_over`] on a given strictness: the line it prints, if any.
fn recorded_over_of(
    rounds: &[Duration],
    want: Duration,
    issues: &str,
    strict: bool,
) -> Option<String> {
    recorded_of(judged(rounds, strict), want, issues, strict)
}

/// A bar ryueda 21.D met (#1112, #1277): with `RYUEDA_BARS=1` a miss
/// fails, as every met bar does; loose, printed and not asserted, as
/// [`recorded`] is, since the time follows a shared runner's cores (#1200).
#[track_caller]
fn held(got: Duration, want: Duration, issues: &str) {
    if let Some(line) = held_of(got, want, issues, strict()) {
        note(&line);
    }
}

/// [`held`] on a given strictness: the line it prints, if any; strict,
/// a miss panics.
fn held_of(got: Duration, want: Duration, issues: &str, strict: bool) -> Option<String> {
    if strict {
        assert!(got < want, "{got:?} against {want:?} ({issues})");
        None
    } else {
        recorded_of(got, want, issues, false)
    }
}

/// [`held`] over several rounds: the worst with `RYUEDA_BARS=1`, else the median.
#[track_caller]
fn held_over(rounds: &[Duration], want: Duration, issues: &str) {
    held(judged(rounds, strict()), want, issues);
}

#[test]
#[should_panic(expected = "against 3s")]
fn a_held_bar_missed_strict_fails() {
    held_of(
        Duration::from_millis(3_100),
        Duration::from_secs(3),
        "#1112",
        true,
    );
}

#[test]
fn a_held_bar_is_printed_loose_and_quiet_when_met() {
    let ms = Duration::from_millis;
    let want = Duration::from_secs(3);
    assert_eq!(held_of(ms(2_900), want, "#1112", true), None);
    assert_eq!(held_of(ms(2_900), want, "#1112", false), None);
    // Loose, a miss of the strict bar is no failure, and one of ten times
    // it is printed, not asserted, as a recorded bar is.
    assert_eq!(held_of(ms(3_100), want, "#1112", false), None);
    let line = held_of(PRE1_COLD, want, "#1112", false);
    assert!(line.unwrap().contains("recorded, not asserted"));
}

// v0.10.0-pre.1's scale board cold check on ubuntu-latest: 41.03 s
// against the loose 30 s (run 46289638145).
const PRE1_COLD: Duration = Duration::from_millis(41_030);

#[test]
fn a_loose_recorded_cold_check_is_printed_not_failed() {
    let line = recorded_of(PRE1_COLD, Duration::from_secs(3), "#1112", false);
    assert!(line.unwrap().contains("recorded, not asserted"));
    assert_eq!(
        recorded_of(
            Duration::from_secs(2),
            Duration::from_secs(3),
            "#1112",
            false
        ),
        None
    );
}

#[test]
fn a_strict_recorded_cold_check_is_accepted_as_before() {
    let ms = Duration::from_millis;
    let want = Duration::from_secs(3);
    let line = recorded_of(PRE1_COLD, want, "#1112", true);
    assert_eq!(line, accepted_of(PRE1_COLD, want, "#1112", true));
    assert!(line.unwrap().contains("unmet, accepted"));
    assert_eq!(recorded_of(ms(2_500), want, "#1112", true), None);
}

#[test]
#[should_panic]
fn a_loose_accepted_cold_check_still_fails_where_recorded_does_not() {
    accepted_of(PRE1_COLD, Duration::from_secs(3), "#1112", false);
}

/// Whether an [`accepted_of`] bar over several rounds would fail asserted
/// loose: never with `RYUEDA_BARS=1` (a miss of the worst round is
/// printed); loose, when the median round is at or over ten times the bar
/// (#1191, #1200). What `accepted_over` judged before question 1428 made
/// every accepted bar over rounds [`recorded_over`].
fn misses(rounds: &[Duration], want: Duration, strict: bool) -> bool {
    !strict && judged(rounds, false) >= bar_of(want, false)
}

fn bar_of(d: Duration, strict: bool) -> Duration {
    if strict { d } else { d * 10 }
}

#[test]
fn the_strict_bar_judges_the_worst_round() {
    let ms = Duration::from_millis;
    let rounds = [ms(120), ms(540), ms(48), ms(84), ms(46)];
    assert_eq!(judged(&rounds, true), ms(540));
}

#[test]
fn the_loose_bar_judges_the_median_round() {
    // v0.10.0-pre.1's rounds on windows-latest (#1200): one stalled scan.
    let ms = Duration::from_millis;
    let rounds = [ms(120), ms(540), ms(48), ms(84), ms(46)];
    assert_eq!(judged(&rounds, false), ms(84));
}

/// Question 1428 (design 1050): the generated board's track write, a bar
/// the owner accepted as unmet in 7.E, asserts its time only with
/// RYUEDA_BARS=1. #1191's windows-latest rounds missed the loose 250 ms
/// on their median; off a quiet machine they are printed, not failed.
#[test]
fn the_generated_boards_track_write_is_recorded_off_a_quiet_machine() {
    let ms = Duration::from_millis;
    let rounds = [ms(240), ms(255), ms(259), ms(260), ms(434)];
    let want = ms(25);
    // Asserted loose, as before question 1428, a shared runner failed.
    assert!(misses(&rounds, want, false));
    // Recorded, it prints instead, and judges the worst round when strict.
    let line = recorded_over_of(&rounds, want, "#1126 to #1130", false).unwrap();
    assert!(line.contains("recorded, not asserted"), "{line}");
    assert!(
        recorded_over_of(&rounds, want, "#1126 to #1130", true)
            .unwrap()
            .contains("unmet, accepted")
    );
}

#[test]
fn a_loose_accepted_bar_over_rounds_passes_one_stalled_round() {
    // The generated board's track write (#1191): 7.G's dry run on
    // windows-latest had a worst of 433.6 ms against the loose 250 ms.
    let ms = Duration::from_millis;
    let rounds = [ms(61), ms(434), ms(58), ms(66), ms(59)];
    assert!(!misses(&rounds, ms(25), false));
}

#[test]
fn a_loose_accepted_bar_over_rounds_fails_when_most_rounds_are_slow() {
    let ms = Duration::from_millis;
    let rounds = [ms(61), ms(434), ms(258), ms(266), ms(259)];
    assert!(misses(&rounds, ms(25), false));
}

#[test]
fn a_loose_scale_board_write_passes_one_stalled_round() {
    // The scale board's top track write (150 ms) and part move (250 ms):
    // one CLI start waiting on a shared runner doesn't fail them loose.
    let ms = Duration::from_millis;
    let rounds = [ms(140), ms(1900), ms(150), ms(145), ms(160)];
    assert!(!misses(&rounds, ms(150), false));
    assert!(!misses(&rounds, ms(250), false));
    assert!(misses(&[ms(1600); 5], ms(150), false));
}

// The burn-down dry run's scale board top track write on windows-latest
// (run 46311589913, #1200): its pour refilled in parallel over tiles, so
// it follows the runner's cores (729 ms on cox-worker-3's 18).
const DRY_RUN_TOP_TRACK: [Duration; 5] = [
    Duration::from_millis(3_450),
    Duration::from_millis(3_910),
    Duration::from_millis(4_380),
    Duration::from_millis(3_620),
    Duration::from_millis(4_100),
];

#[test]
fn a_loose_recorded_scale_board_write_is_printed_not_failed() {
    let ms = Duration::from_millis;
    let rounds = DRY_RUN_TOP_TRACK;
    assert_eq!(judged(&rounds, false), ms(3_910));
    // On the median, as accepted_over would have judged it: a miss.
    assert!(misses(&rounds, ms(150), false));
    let line = recorded_over_of(&rounds, ms(150), "#1200", false).unwrap();
    assert!(line.contains("recorded, not asserted"), "{line}");
    assert!(line.contains("3.91s"), "{line}");
    assert!(line.contains("1.5s"), "{line}");
    // Under the loose bar it prints nothing.
    assert_eq!(
        recorded_over_of(&[ms(700); 5], ms(150), "#1200", false),
        None
    );
}

#[test]
fn a_strict_recorded_scale_board_write_is_accepted_on_its_worst() {
    let ms = Duration::from_millis;
    let rounds = DRY_RUN_TOP_TRACK;
    let line = recorded_over_of(&rounds, ms(150), "#1200", true);
    assert_eq!(line, accepted_of(ms(4_380), ms(150), "#1200", true));
    assert!(line.unwrap().contains("unmet, accepted"));
    assert_eq!(
        recorded_over_of(&[ms(100); 5], ms(150), "#1200", true),
        None
    );
}

#[test]
fn a_strict_accepted_bar_over_rounds_reports_its_worst_and_never_fails() {
    // With RYUEDA_BARS=1 an accepted miss is printed (the worst round),
    // not failed.
    let ms = Duration::from_millis;
    let rounds = [ms(30), ms(39), ms(31)];
    assert!(!misses(&rounds, ms(25), true));
    assert_eq!(judged(&rounds, true), ms(39));
}

/// How many times the 10,000-occurrence project is loaded (#1244).
const LOADS: usize = 3;

/// The cold time judged against the 10,000-occurrence bar: the best of
/// the project's loads, then flatten and ERC (`after`). One stalled read
/// of files just written is the runner's disk, not ryueda (#1244); every
/// load slow is still a miss.
fn cold_of(loads: &[Duration], after: Duration) -> Duration {
    loads.iter().min().copied().unwrap_or_default() + after
}

#[test]
fn the_cold_load_judges_the_best_of_its_loads() {
    let ms = Duration::from_millis;
    let want = Duration::from_secs(1);
    // #1244: run 46468655728's load on ubuntu-24.04-arm stalled for
    // 11.84 s; the same code's loads took 6.5 to 12 ms in other runs.
    let stalled = [ms(11_841), ms(12), ms(10)];
    let cold = cold_of(&stalled, ms(155));
    assert_eq!(cold, ms(165));
    assert!(cold < bar_of(want, false));
    assert!(cold < bar_of(want, true));
    // Every load slow still misses the loose bar.
    let slow = [ms(11_841), ms(10_200), ms(10_050)];
    assert!(cold_of(&slow, ms(155)) >= bar_of(want, false));
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn ten_thousand_occurrences_flatten_and_check_within_the_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    generated::write(&board, 100, 100);
    let design = ryueda::id::Id::parse("d", "design").unwrap();
    // The project is loaded three times and the best is judged (#1244):
    // the files were written just now, and a runner's writeback can stall
    // the first read of them.
    let mut loads = Vec::new();
    let mut p = None;
    for _ in 0..LOADS {
        let start = Instant::now();
        p = Some(ryueda::project::Project::load(&board).unwrap());
        loads.push(start.elapsed());
    }
    let p = p.unwrap();
    let start = Instant::now();
    let n = ryueda::netlist::flatten(&p, &design).unwrap();
    let flattened = start.elapsed();
    let found = ryueda::erc::check_netlist(&p, &n);
    let checked = start.elapsed();
    let cold = cold_of(&loads, checked);
    println!(
        "{} occurrences, {} nets: loaded in {loads:?} (best judged), flattened in {flattened:?}, ERC done by {checked:?}; judged {cold:?} ({} findings)",
        n.occurrences.len(),
        n.nets.len(),
        found.len()
    );
    assert_eq!(n.occurrences.len(), 10_000);
    assert!(n.nets.len() >= 19_900, "{}", n.nets.len());
    in_time!(cold < bar(Duration::from_secs(1)), "{cold:?}");

    // Through a warm daemon, as an agent sees it: one CLI call to write,
    // one to read what it wrote.
    let run = dir.path().join("run");
    let ryueda = |args: &[&str]| {
        let mut cmd = Command::cargo_bin("ryueda").unwrap();
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(&board)
            .env("RYUEDA_RUNTIME_DIR", &run)
            .env("RYUEDA_CONFIG_DIR", dir.path().join("config"))
            .env("RYUEDA_IDLE_TIMEOUT", "60")
            .env_remove("RYUEDA_NO_DAEMON");
        // No person's distributor keys or API, in the daemon it starts too.
        for v in ryueda_parts::distributor::env_vars() {
            cmd.env_remove(v);
        }
        // No KiCad of this machine's: a scenario sets its own.
        for v in ryueda_parts::kicad::env_vars() {
            cmd.env_remove(v);
        }
        cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
        let out = cmd.args(args).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        v
    };
    // Warm: the daemon started, the project read, a write made.
    ryueda(&["block", "show", "top"]);
    ryueda(&["net", "rename", "top/l1", "LINK1_W"]);
    let mut worst = Duration::ZERO;
    // Each round's phases (#981): a request the daemon answers without
    // the project (a CLI process and its connection, no work), the write
    // and the read; then what the daemon itself spent on each.
    let mut rounds = Vec::new();
    let mut each = Vec::new();
    for i in 0..5 {
        let t = Instant::now();
        ryueda(&["daemon", "status"]);
        let bare = t.elapsed();
        let start = Instant::now();
        ryueda(&["net", "rename", "top/l1", &format!("LINK1_{i}")]);
        let write = start.elapsed();
        ryueda(&["net", "show", "top/l1"]);
        let both = start.elapsed();
        worst = worst.max(both);
        each.push(both);
        rounds.push(format!(
            "{:.1}/{:.1}/{:.1}",
            bare.as_secs_f64() * 1e3,
            write.as_secs_f64() * 1e3,
            (both - write).as_secs_f64() * 1e3
        ));
    }
    // A busy session answers without timings (#981): asked again (#1238).
    let start = std::time::Instant::now();
    let spent = loop {
        let s = ryueda(&["daemon", "status", "--timings"]);
        if s["result"]["timings"].is_object() {
            break s;
        }
        assert!(start.elapsed().as_secs() < 10, "never any timings: {s}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let method = |m: &str| {
        let t = &spent["result"]["timings"]["methods"][m];
        format!(
            "{m} x{} held {:.1} ms, waited {:.1} ms, {} publishes {:.1} ms",
            t["count"],
            t["held_ms"].as_f64().unwrap_or(0.0),
            t["wait_ms"].as_f64().unwrap_or(0.0),
            t["publishes"],
            t["publish_ms"].as_f64().unwrap_or(0.0)
        )
    };
    let median = judged(&each, false);
    println!(
        "a write and the next read through a warm daemon: {worst:?} at worst of five, {median:?} the median"
    );
    let sync = &spent["result"]["timings"]["syncer"];
    println!(
        "  rounds (bare CLI/write/read, ms): {}; daemon: {}; {}; {}; {}; {}; {}; {}; files read {}; syncer: {} batches, {} files, {:.1} ms, longest batch {:.1} ms, longest file {:.1} ms",
        rounds.join(" "),
        method("net.rename"),
        method("net.show"),
        method("session.refresh"),
        method("write.prepare"),
        method("write.files"),
        method("write.adopt"),
        method("refresh.scan"),
        spent["result"]["timings"]["methods"]["refresh.reads"]["count"],
        sync["batches"],
        sync["files"],
        sync["total_ms"].as_f64().unwrap_or(0.0),
        sync["longest_batch_ms"].as_f64().unwrap_or(0.0),
        sync["longest_file_ms"].as_f64().unwrap_or(0.0)
    );
    let _ = Command::cargo_bin("ryueda")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(&board)
        .env("RYUEDA_RUNTIME_DIR", &run)
        .args(["daemon", "stop"])
        .output();
    // The worst of five with RYUEDA_BARS=1; loose, the median (#1200).
    let got = judged(&each, strict());
    in_time!(got < bar(Duration::from_millis(50)), "{got:?}");
}

/// Design 348's bar for plan 2.F: annotating a design of 10,000
/// component occurrences (every unlocked designator, its blocks laid out
/// in memory to order them) takes under a second, the project loaded.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn annotating_ten_thousand_occurrences_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    generated::write(&board, 100, 100);
    let p = ryueda::project::Project::load(&board).unwrap();
    let start = Instant::now();
    let plan = ryueda::annotate::plan(
        &p,
        Some("d"),
        ryueda::annotate::Order::Down,
        ryueda::annotate::Reset::All,
    )
    .unwrap();
    let took = start.elapsed();
    println!(
        "annotate --reset all over 10,000 occurrences: {} changes in {took:?}",
        plan.changes.len()
    );
    in_time!(took < bar(Duration::from_secs(1)), "{took:?}");
}

/// Design 518's bars: on the 10,000-occurrence design in a repository,
/// `diff --netlist` from HEAD (read from Git's objects) within 1 s, and
/// `merge status` of a clean merge (two branches renaming a net each)
/// within 2 s, the session already open as a daemon's is.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_netlist_diff_and_a_clean_merges_status_are_within_their_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    generated::write(&board, 100, 100);
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&board)
            .env("GIT_CONFIG_GLOBAL", dir.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .args([
                "-c",
                "init.defaultBranch=main",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    let rename = |path: &str, name: &str| {
        let at = board.join(path);
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
        v["name"] = serde_json::json!(name);
        std::fs::write(&at, ryueda::canonical::to_string(&v)).unwrap();
    };
    // diff --netlist: a link renamed in the working files.
    rename("blocks/top/nets/l1.json", "LINK1_W");
    let mut s = ryueda::session::Session::open(&board).unwrap();
    let opts = ryueda::diff::Options {
        netlist: true,
        ..Default::default()
    };
    let start = Instant::now();
    let d = ryueda::diff::between(&mut s, "HEAD", "working", &opts).unwrap();
    let diffed = start.elapsed();
    assert!(d.to_string().contains("LINK1_W"));
    // A clean merge: theirs renames a link, ours a channel's spare net.
    git(&["checkout", "-q", "--", "."]);
    git(&["checkout", "-q", "-b", "theirs"]);
    rename("blocks/top/nets/l2.json", "LINK2_T");
    git(&["commit", "-q", "-a", "-m", "theirs"]);
    git(&["checkout", "-q", "main"]);
    rename("blocks/ch/nets/s0.json", "SPARE0_O");
    git(&["commit", "-q", "-a", "-m", "ours"]);
    git(&["merge", "--no-commit", "-q", "theirs"]);
    let mut s = ryueda::session::Session::open(&board).unwrap();
    let start = Instant::now();
    let v = ryueda::validate::status(&mut s).unwrap();
    let status = start.elapsed();
    println!(
        "10,000 occurrences: diff --netlist from HEAD in {diffed:?}; a clean merge's status in {status:?} ({} warnings, {} already failing)",
        v["warnings"].as_array().map_or(0, Vec::len),
        v["already_failing"]["count"].as_u64().unwrap_or(0) as usize
    );
    assert_eq!(v["clean"], true, "{}", v["conflicts"]);
    in_time!(diffed < bar(Duration::from_secs(1)), "{diffed:?}");
    in_time!(status < bar(Duration::from_secs(2)), "{status:?}");
}

/// Design 347's bar: a search over 10,000 library components takes under
/// 50 ms on one thread (the project already loaded).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_search_of_ten_thousand_library_components_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    parts::write(dir.path(), 10_000, false);
    let p = ryueda::project::Project::load(dir.path()).unwrap();
    let search = ryueda::parts::Search {
        category: Some("capacitor".into()),
        conditions: vec![
            "capacitance=100nF".into(),
            "voltage_rating>=16V".into(),
            "package=0402".into(),
        ],
        ..Default::default()
    };
    let one = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    one.install(|| ryueda::parts::search(&p, &search, &Default::default()).unwrap());
    let mut worst = Duration::ZERO;
    for _ in 0..5 {
        let start = Instant::now();
        let v = one.install(|| ryueda::parts::search(&p, &search, &Default::default()).unwrap());
        worst = worst.max(start.elapsed());
        assert!(!v["results"].as_array().unwrap().is_empty());
    }
    println!("a search over 10,000 library components on one thread: {worst:?} at worst of five");
    in_time!(worst < bar(Duration::from_millis(50)), "{worst:?}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_jlc_catalogue_searches_under_its_bar() {
    // The catalogue's size: jlcparts' totalComponents as plan 387's live
    // run measured it (2026-11-06); RYUEDA_JLC_PARTS sets another.
    let n: usize = std::env::var("RYUEDA_JLC_PARTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(370_668);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("jlc");
    let recs = ryueda_parts::jlc::testing::seeded(n);
    ryueda_parts::jlc::index::write_next(&root, &recs, 1, "seeded").unwrap();
    ryueda_parts::jlc::index::swap(&root).unwrap();
    drop(recs);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    pool.install(|| {
        use ryueda_parts::source::Source;
        let jlc = ryueda_parts::jlc::Jlc::open(&root).unwrap().unwrap();
        let q = ryueda_parts::query::Query {
            category: Some(ryueda_parts::category::Category::Capacitor),
            conditions: ["capacitance=100nF", "voltage_rating>=16V", "package=0402"]
                .iter()
                .map(|c| ryueda_parts::query::Condition::parse(c).unwrap())
                .collect(),
            stock: Some(1000),
            basic: true,
            limit: 20,
        };
        let t = Instant::now();
        let first = jlc.search(&q, &Default::default()).unwrap();
        let load = t.elapsed();
        assert!(!first.is_empty(), "the seeded catalogue has 100 nF 0402 parts");
        let worst = (0..5)
            .map(|_| {
                let t = Instant::now();
                jlc.search(&q, &Default::default()).unwrap();
                t.elapsed()
            })
            .max()
            .unwrap();
        println!(
            "jlc search over {n} parts on one thread: first (loading capacitors) {load:?}, worst of five after {worst:?}"
        );
        in_time!(worst <= bar(Duration::from_millis(500)), "{worst:?}");
    });
}

/// Design 519's bar: a 500-part block's sheet drawn again within 150 ms
/// of the write that edited one of its values, through a warm daemon
/// (ten times looser without RYUEDA_BARS=1), and the edit itself within
/// 500 ms (design 1374, question 1921). Unmet until ryueda 21.A (#802):
/// the fixture's resistor pointed its pins into its body, so every
/// layout broke `through` and every read laid 500 parts out from nothing
/// (3.5 s).
#[test]
fn an_edited_sheet_is_drawn_again_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    // One channel of 500 resistors: block `ch`.
    generated::write(&board, 1, 500);
    let run = dir.path().join("run");
    // The read's stages (ryueda 26.A): the daemon inherits this.
    let profile = dir.path().join("profile.txt");
    let ryueda = |args: &[&str]| {
        let mut cmd = Command::cargo_bin("ryueda").unwrap();
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(&board)
            .env("RYUEDA_PROFILE", &profile)
            .env("RYUEDA_RUNTIME_DIR", &run)
            .env("RYUEDA_CONFIG_DIR", dir.path().join("config"))
            .env("RYUEDA_IDLE_TIMEOUT", "120")
            .env_remove("RYUEDA_NO_DAEMON");
        for v in ryueda_parts::distributor::env_vars() {
            cmd.env_remove(v);
        }
        // No KiCad of this machine's: a scenario sets its own.
        for v in ryueda_parts::kicad::env_vars() {
            cmd.env_remove(v);
        }
        cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
        let out = cmd.args(args).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        v["result"].clone()
    };
    let start = Instant::now();
    ryueda(&["layout", "--block", "ch"]);
    println!("500 parts laid out in {:?}", start.elapsed());
    // The layout keeps every hard rule, so nothing reads it as broken and
    // lays the block out from nothing (#802: the old fixture's resistor
    // pointed into its body, and every read laid 500 parts out anew).
    {
        let p = ryueda::project::Project::load(&board).unwrap();
        let ch = ryueda::id::Id::parse("ch", "block").unwrap();
        let laid = ryueda::schem::lay(
            &p,
            &p.conn.blocks[&ch],
            None,
            &[],
            ryusch::input::Relayout::None,
        )
        .unwrap();
        assert!(laid.invalid.is_none(), "{:?}", laid.invalid);
        assert!(!laid.stale, "laid out over itself it moved");
    }
    let before = ryueda(&["scene", "--block", "ch"]);
    let sheet = before["sheet"].as_str().unwrap().to_owned();
    let part = before["owners"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "component")
        .unwrap()["ref"]
        .as_str()
        .unwrap()
        .to_owned();
    let start = Instant::now();
    ryueda(&["component", "edit", &part, "--value", "22 kOhm"]);
    let wrote = start.elapsed();
    std::fs::write(&profile, "").unwrap();
    let start = Instant::now();
    let after = ryueda(&["scene", "--block", "ch", "--sheet", &sheet]);
    let drawn = start.elapsed();
    print_stages(&profile, drawn);
    derived_once(&profile);
    println!(
        "  {}",
        refresh_split(&ryueda(&["daemon", "status", "--timings"]))
    );
    ryueda(&["daemon", "stop"]);
    let hash = |v: &serde_json::Value| {
        v["owners"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["ref"] == part.as_str())
            .unwrap()["hash"]
            .clone()
    };
    assert_ne!(hash(&after), hash(&before), "{part}'s drawing moved");
    println!(
        "{part} edited in {wrote:?}; its sheet ({} owners) drawn again in {drawn:?}",
        after["owners"].as_array().unwrap().len()
    );
    in_time!(drawn < bar(Duration::from_millis(150)), "{drawn:?}");
    // The edit itself (question 1921, answered by the coxswain; design
    // 1374): one lay-out over the previous layout, never 500 parts from
    // nothing.
    in_time!(
        wrote < bar(Duration::from_millis(500)),
        "the edit: {wrote:?}"
    );
}

/// A harnessed block's write within the layout bars (plan 18.C Task 31):
/// the RP2040 with its flash in a child block on a bus port and an SPI
/// harness (`rp2040::harnessed`), through a warm daemon; over 21 rounds
/// a value of the flash's U1 edited (design 1374's 500 ms for the edit)
/// and the flash's sheet and the top's sheet with its instance drawn
/// again (design 519's 150 ms each), ten times looser without
/// RYUEDA_BARS=1. The times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_harnessed_blocks_write_is_within_the_layout_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("rp2040");
    std::fs::create_dir_all(&board).unwrap();
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for args in rp2040::script().into_iter().chain(rp2040::harnessed()) {
        ryueda(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    ryueda(&["layout"]);
    // The top's sheet the instance is on.
    let top = ryueda(&["scene", "--block", "mitayi"]);
    let sheet = top["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["sheet"].as_str())
        .find(|s| {
            ryueda(&["scene", "--block", "mitayi", "--sheet", s])["owners"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["kind"] == "instance")
        })
        .expect("the flash's instance is drawn")
        .to_owned();
    let (mut writes, mut draws) = (Vec::new(), Vec::new());
    for i in 0..21 {
        let start = Instant::now();
        ryueda(&[
            "component",
            "edit",
            "flash/u1",
            "--value",
            &format!("W25Q32 r{i}"),
        ]);
        writes.push(start.elapsed());
        let start = Instant::now();
        ryueda(&["scene", "--block", "flash"]);
        let flash = start.elapsed();
        let start = Instant::now();
        ryueda(&["scene", "--block", "mitayi", "--sheet", &sheet]);
        draws.push(flash.max(start.elapsed()));
    }
    ryueda(&["daemon", "stop"]);
    let strict = strict();
    let (wrote, drawn) = (judged(&writes, strict), judged(&draws, strict));
    println!(
        "harnessed block: the edit {wrote:?} (bar {:?}), its sheets drawn again {drawn:?} (bar {:?}); rounds {writes:?} {draws:?}",
        bar(Duration::from_millis(500)),
        bar(Duration::from_millis(150))
    );
    in_time!(
        wrote < bar(Duration::from_millis(500)),
        "the edit: {wrote:?}"
    );
    in_time!(drawn < bar(Duration::from_millis(150)), "drawn: {drawn:?}");
}

/// A part dropped by a drag (ryueda 25.D, #2019) on the 500-part sheet
/// and on the RP2040's, through a warm daemon: the write within a value
/// edit's 500 ms (question 1921) and the sheet drawn again within design
/// 519's 150 ms, the worst of twelve drops each (loose, the median under
/// ten times that). The bars hold the window's drops, sent with the fixes
/// untried (#2227). The same drops sent by plain `place` are timed and
/// printed only: the owner's decision, 2026-12-30. Each way starts from a
/// fresh project. The times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_dropped_part_is_written_and_drawn_within_its_bars() {
    // How a drop is sent, what `place` is given for it, and whether its
    // times are held to the bars or only printed.
    let ways: [(&str, &[&str], bool); 2] = [
        ("place", &[], false),
        ("window", &["--skip-fix-trials"], true),
    ];
    for (way, flags, held) in ways {
        let dir = tempfile::tempdir().unwrap();
        let five = dir.path().join("five");
        generated::write(&five, 1, 500);
        let rp2040 = dir.path().join("rp2040");
        std::fs::create_dir_all(&rp2040).unwrap();
        for (board, block) in [(&five, "ch"), (&rp2040, "mitayi")] {
            let run = dir.path().join(format!("run-{block}"));
            let ryueda = |args: &[&str]| warm_envelope(board, &run, dir.path(), &[], args);
            let ok = |args: &[&str]| {
                let v = ryueda(args);
                assert_eq!(v["ok"], true, "{args:?}: {v}");
                v["result"].clone()
            };
            if block == "mitayi" {
                ok(&["init"]);
                for args in rp2040::script() {
                    ok(&args.iter().map(String::as_str).collect::<Vec<_>>());
                }
            }
            ok(&["layout", "--block", block]);
            let scene = ok(&["scene", "--block", block]);
            let parts: Vec<&str> = scene["owners"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["kind"] == "component")
                .filter_map(|o| o["ref"].as_str()?.split('/').nth(1))
                .collect();
            let (mut writes, mut draws, mut refused) = (Vec::new(), Vec::new(), 0);
            'drops: for part in &parts {
                for side in ["up", "left"] {
                    let shift = format!("shift {part} {side} 1 alone");
                    let args = [&["place", block, "--move", &shift], flags].concat();
                    let start = Instant::now();
                    let v = ryueda(&args);
                    let wrote = start.elapsed();
                    if v["ok"] != true {
                        assert_eq!(v["error"]["code"], "layout_rule", "{v}");
                        refused += 1;
                        continue;
                    }
                    writes.push(wrote);
                    let start = Instant::now();
                    ok(&["scene", "--block", block]);
                    draws.push(start.elapsed());
                    if writes.len() == 12 {
                        break 'drops;
                    }
                }
            }
            ok(&["daemon", "stop"]);
            assert_eq!(writes.len(), 12, "{way}, {block}: {refused} refused");
            let (wrote, drawn) = (judged(&writes, strict()), judged(&draws, strict()));
            println!(
                "{way}, {block}: a drop written in {wrote:?} ({writes:?}), its sheet drawn in {drawn:?} ({draws:?}), {refused} refused"
            );
            if !held {
                continue;
            }
            in_time!(
                wrote < bar(Duration::from_millis(500)),
                "{way}, {block}, the drop: {wrote:?}"
            );
            in_time!(
                drawn < bar(Duration::from_millis(150)),
                "{way}, {block}, drawn: {drawn:?}"
            );
        }
    }
}

/// `git` in `dir` without anyone's config, a fixed identity and dates.
fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", dir.join("..").join("no-gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `ryueda` in `board` through a warm daemon run from `run` (config under
/// `top`, no distributor keys), its result; it must succeed.
fn warm<'a>(
    board: &'a Path,
    run: &'a Path,
    top: &'a Path,
) -> impl Fn(&[&str]) -> serde_json::Value + 'a {
    warm_with(board, run, top, Vec::new())
}

/// `ryueda args` on the warm daemon as [`warm_with`] runs it, its whole
/// envelope, whether it succeeded or not.
fn warm_envelope(
    board: &Path,
    run: &Path,
    top: &Path,
    env: &[(String, String)],
    args: &[&str],
) -> serde_json::Value {
    let mut cmd = Command::cargo_bin("ryueda").unwrap();
    // No repository above the test's folder is found (#1004).
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    cmd.current_dir(board)
        .env("RYUEDA_RUNTIME_DIR", run)
        .env("RYUEDA_CONFIG_DIR", top.join("config"))
        .env("RYUEDA_IDLE_TIMEOUT", "120")
        .env_remove("RYUEDA_NO_DAEMON");
    for v in ryueda_parts::distributor::env_vars() {
        cmd.env_remove(v);
    }
    // No KiCad of this machine's: a scenario sets its own.
    for v in ryueda_parts::kicad::env_vars() {
        cmd.env_remove(v);
    }
    cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.args(args).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

/// [`warm`] with `env` set too.
fn warm_with<'a>(
    board: &'a Path,
    run: &'a Path,
    top: &'a Path,
    env: Vec<(String, String)>,
) -> impl Fn(&[&str]) -> serde_json::Value + 'a {
    move |args: &[&str]| {
        let mut cmd = Command::cargo_bin("ryueda").unwrap();
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(board)
            .env("RYUEDA_RUNTIME_DIR", run)
            .env("RYUEDA_CONFIG_DIR", top.join("config"))
            .env("RYUEDA_IDLE_TIMEOUT", "120")
            .env_remove("RYUEDA_NO_DAEMON");
        for v in ryueda_parts::distributor::env_vars() {
            cmd.env_remove(v);
        }
        // No KiCad of this machine's: a scenario sets its own.
        for v in ryueda_parts::kicad::env_vars() {
            cmd.env_remove(v);
        }
        cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
        for (k, v) in &env {
            cmd.env(k, v);
        }
        let out = cmd.args(args).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        v["result"].clone()
    }
}

/// The KiCad generator's project imports whole (ryueda 11.B): one block
/// placed twice, every occurrence placed on the board, every link of
/// every chain a track, and `import check` clean.
#[test]
fn the_kicad_generators_project_imports_whole() {
    let dir = tempfile::tempdir().unwrap();
    let pro = kicad_gen::write(&dir.path().join("src"), 2, 20);
    let board = dir.path().join("p");
    std::fs::create_dir_all(&board).unwrap();
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    let a = ryueda(&["import", "design", pro.to_str().unwrap()]);
    let count = |part: &str| {
        a["written"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x.as_str().unwrap().contains(part))
            .count()
    };
    let in_blocks = |part: &str| {
        a["written"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| {
                let x = x.as_str().unwrap();
                x.starts_with("blocks/") && x.contains(part)
            })
            .count()
    };
    assert_eq!(in_blocks("/components/"), 20, "one cell block: {a}");
    assert_eq!(in_blocks("/instances/"), 2, "placed twice");
    assert_eq!(count("/placements/"), 40, "every occurrence");
    assert_eq!(count("/tracks/"), 38, "every link");
    let notes = &a["notes"]["counts"];
    assert!(
        notes.get("import_dropped").is_none() && notes.get("import_rounded").is_none(),
        "{notes}"
    );
    let c = ryueda(&["import", "check", "gen"]);
    assert_eq!(c["ok"], true, "{c}");
    ryueda(&["daemon", "stop"]);
}

/// Design 1145's bars (ryueda 11.B): a generated KiCad project of 3,000
/// parts (one 300-part sheet placed ten times, with its board) imported
/// from nothing through a warm daemon within 10 s, and updated after one
/// value changed within 2 s: the worst of three with RYUEDA_BARS=1, else
/// the median, ten times looser. The import writes the source's places as
/// seeds and lays nothing out (the owner's choice, 2026-12-05): the sheet's
/// first layout, when it is first shown, is printed beside them, not
/// asserted.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_kicad_project_imports_and_updates_within_its_bars() {
    let mut imports = Vec::new();
    let mut updates = Vec::new();
    let mut first_view = Vec::new();
    for round in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let pro = kicad_gen::write(&src, 10, 300);
        let board = dir.path().join("p");
        std::fs::create_dir_all(&board).unwrap();
        let run = dir.path().join("run");
        let ryueda = warm(&board, &run, dir.path());
        ryueda(&["init"]);
        ryueda(&["info"]);
        let t = Instant::now();
        let a = ryueda(&["import", "design", pro.to_str().unwrap()]);
        imports.push(t.elapsed());
        let placed = a["written"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x.as_str().unwrap().contains("/placements/"))
            .count();
        assert_eq!(placed, 3_000, "every occurrence placed");
        let cell = src.join("cell.kicad_sch");
        let text = std::fs::read_to_string(&cell).unwrap();
        std::fs::write(
            &cell,
            text.replacen(kicad_gen::FIRST_VALUE, "(property \"Value\" \"22k\"", 1),
        )
        .unwrap();
        let t = Instant::now();
        let u = ryueda(&["import", "update", "gen"]);
        updates.push(t.elapsed());
        assert!(!u["changed"].as_array().unwrap().is_empty(), "{u}");
        if round == 0 {
            // The cell's first layout over its seed: its sheet first shown.
            let d = ryueda(&["design", "list"]);
            let root = d["designs"][0]["root"].as_str().unwrap().to_owned();
            let blocks = ryueda(&["block", "list"]);
            let cell_block = blocks["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b["id"].as_str().unwrap().to_owned())
                .find(|b| *b != root)
                .unwrap();
            let t = Instant::now();
            ryueda(&["layout", "--block", &cell_block]);
            first_view.push(t.elapsed());
        }
        ryueda(&["daemon", "stop"]);
    }
    println!("a 3,000-part KiCad project imported through a warm daemon: {imports:?}");
    println!("updated after one value changed: {updates:?}");
    println!("its 300-part sheet first laid out (recorded, not a bar): {first_view:?}");
    let strict = strict();
    in_time!(
        judged(&imports, strict) < bar(Duration::from_secs(10)),
        "{imports:?}"
    );
    in_time!(
        judged(&updates, strict) < bar(Duration::from_secs(2)),
        "{updates:?}"
    );
}

/// ryueda 23.E's bar (#1769): the same 3,000-part project with its
/// designators shown on silk, so the board carries tens of thousands of
/// findings (each round asserts at least 30,000), updated after one value
/// changed through a warm daemon within 2 s, judged like
/// `a_kicad_project_imports_and_updates_within_its_bars`.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_dense_kicad_board_updates_within_its_bar() {
    let mut updates = Vec::new();
    for _ in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let pro = kicad_gen::write_with(&src, 10, 300, kicad_gen::Shown::Designators);
        let board = dir.path().join("p");
        std::fs::create_dir_all(&board).unwrap();
        let run = dir.path().join("run");
        let ryueda = warm(&board, &run, dir.path());
        ryueda(&["init"]);
        ryueda(&["info"]);
        ryueda(&["import", "design", pro.to_str().unwrap()]);
        let list = ryueda(&["board", "list"]);
        let id = list["boards"][0]["id"].as_str().unwrap().to_owned();
        let status = ryueda(&["board", "status", &id]);
        let findings = status["errors"].as_u64().unwrap() + status["warnings"].as_u64().unwrap();
        assert!(findings >= 30_000, "a dense board: {status}");
        let cell = src.join("cell.kicad_sch");
        let text = std::fs::read_to_string(&cell).unwrap();
        std::fs::write(
            &cell,
            text.replacen(kicad_gen::FIRST_VALUE, "(property \"Value\" \"22k\"", 1),
        )
        .unwrap();
        let t = Instant::now();
        let u = ryueda(&["import", "update", "gen"]);
        updates.push(t.elapsed());
        assert!(!u["changed"].as_array().unwrap().is_empty(), "{u}");
        ryueda(&["daemon", "stop"]);
    }
    println!("a dense 3,000-part board updated after one value changed: {updates:?}");
    in_time!(
        judged(&updates, strict()) < bar(Duration::from_secs(2)),
        "{updates:?}"
    );
}

/// Design 688's bar: a compare scene of the RP2040's largest sheet
/// against HEAD through a warm daemon, under 100 ms with the revision's
/// lay-out kept (another sheet of the block asked first: the working
/// block is laid out again, the revision's isn't), under 50 ms kept
/// whole. The times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_compare_scene_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("rp2040");
    std::fs::create_dir_all(&board).unwrap();
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for args in rp2040::script() {
        ryueda(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    ryueda(&["layout"]);
    git(&board, &["init", "-q"]);
    git(&board, &["add", "."]);
    git(&board, &["commit", "-q", "-m", "rp2040"]);
    let first = ryueda(&["scene", "--block", "mitayi", "--compare", "HEAD"]);
    let sheets: Vec<String> = first["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["sheet"].as_str().map(str::to_owned))
        .collect();
    let largest = sheets
        .iter()
        .max_by_key(|s| {
            ryueda(&["scene", "--block", "mitayi", "--sheet", s])["owners"]
                .as_array()
                .unwrap()
                .len()
        })
        .unwrap()
        .clone();
    let other = sheets.iter().find(|s| **s != largest).unwrap().clone();
    ryueda(&[
        "scene",
        "--block",
        "mitayi",
        "--sheet",
        &other,
        "--compare",
        "HEAD",
    ]);
    let t = Instant::now();
    ryueda(&[
        "scene",
        "--block",
        "mitayi",
        "--sheet",
        &largest,
        "--compare",
        "HEAD",
    ]);
    let kept_lay_out = t.elapsed();
    let t = Instant::now();
    ryueda(&[
        "scene",
        "--block",
        "mitayi",
        "--sheet",
        &largest,
        "--compare",
        "HEAD",
    ]);
    let kept_whole = t.elapsed();
    ryueda(&["daemon", "stop"]);
    println!(
        "rp2040 {largest} compared with HEAD: revision kept {kept_lay_out:?}, scene kept {kept_whole:?}"
    );
    in_time!(
        kept_lay_out < bar(Duration::from_millis(100)),
        "{kept_lay_out:?}"
    );
    in_time!(
        kept_whole < bar(Duration::from_millis(50)),
        "{kept_whole:?}"
    );
}

/// A rule edit's dry-run delta on the RP2040 (design 1361's bar: 150 ms,
/// ryueda 19.D): what the Rules tile asks after each keystroke, through a
/// warm daemon. The times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_rule_edits_dry_run_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in rp2040_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(rp2040_board::script())
    {
        ryueda(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    let id = rp2040_board::BOARD;
    ryueda(&["board", "rules", "show", id]);
    ryueda(&["board", "drc", id]);
    let mut rounds = Vec::new();
    for w in ["0.1mm", "0.11mm", "0.12mm", "0.1mm", "0.13mm"] {
        let t = Instant::now();
        let a = ryueda(&[
            "board",
            "rules",
            "set",
            id,
            &format!("clearance={w}"),
            "--dry-run",
        ]);
        rounds.push(t.elapsed());
        assert!(a["checks"]["boards"][0]["drc"].is_object(), "{a}");
    }
    let got = judged(&rounds, strict());
    eprintln!("rule edit dry run, RP2040: {got:?} (rounds {rounds:?})");
    in_time!(
        got <= bar(Duration::from_millis(150)),
        "{got:?} over the bar"
    );
}

/// Design 688's bar: a 500-part block's compare scene drawn again within
/// 150 ms of a value edit, through a warm daemon (ten times looser
/// without RYUEDA_BARS=1). Met in ryueda 21.A (#802; see the test above).
/// The redraw must take HEAD from the session's caches, which `daemon
/// status` counts (#1679), on any machine.
#[test]
fn a_redraw_while_comparing_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    generated::write(&board, 1, 500);
    let run = dir.path().join("run");
    // The read's stages (ryueda 26.A): the daemon inherits this.
    let profile = dir.path().join("profile.txt");
    let ryueda = warm_with(
        &board,
        &run,
        dir.path(),
        vec![(
            "RYUEDA_PROFILE".into(),
            profile.to_string_lossy().into_owned(),
        )],
    );
    ryueda(&["layout", "--block", "ch"]);
    git(&board, &["init", "-q"]);
    git(&board, &["add", "."]);
    git(&board, &["commit", "-q", "-m", "five hundred"]);
    let before = ryueda(&["scene", "--block", "ch", "--compare", "HEAD"]);
    let sheet = before["sheet"].as_str().unwrap().to_owned();
    let part = before["owners"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "component")
        .unwrap()["ref"]
        .as_str()
        .unwrap()
        .to_owned();
    ryueda(&["component", "edit", &part, "--value", "22 kOhm"]);
    let status = || ryueda(&["daemon", "status"]);
    let read = reads_of(status);
    std::fs::write(&profile, "").unwrap();
    let start = Instant::now();
    let after = ryueda(&[
        "scene",
        "--block",
        "ch",
        "--sheet",
        &sheet,
        "--compare",
        "HEAD",
    ]);
    let drawn = start.elapsed();
    print_stages(&profile, drawn);
    derived_once(&profile);
    println!(
        "  {}",
        refresh_split(&ryueda(&["daemon", "status", "--timings"]))
    );
    // The bar's intent on any machine (#1679): HEAD came from the
    // session's caches, neither read from Git nor laid out again; only
    // the working block was.
    assert_eq!(
        reads_of(status),
        read,
        "the redraw read or laid out HEAD again"
    );
    ryueda(&["daemon", "stop"]);
    let mark = after["owners"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["ref"] == part.as_str())
        .unwrap()["mark"]
        .clone();
    assert_eq!(mark, "changed", "{part} is marked");
    println!("{part} edited; its compare sheet drawn again in {drawn:?}");
    // Loose: twice the worst full.yml run recorded on ubuntu-24.04-arm's
    // debug build (1.52 s in dry run 49798622519, 1.508 s in nightly run
    // 50455984995; twenty isolated runs took 0.99-1.10 s), as #1429 did.
    in_time!(
        drawn < bar_or(Duration::from_millis(150), Duration::from_millis(3100)),
        "{drawn:?}"
    );
}

/// What `daemon status` counts as read afresh. Status never waits: while a
/// request holds the session it answers `busy` and no counts, so it is
/// asked again until they are there, for ten seconds (#1908).
fn reads_of(status: impl Fn() -> serde_json::Value) -> serde_json::Value {
    let start = Instant::now();
    loop {
        let s = status();
        if s["session"]["reads"].is_object() {
            return s["session"]["reads"].clone();
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "daemon status never had its counts: {s}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_busy_daemon_is_asked_again_for_its_counts() {
    let asked = std::cell::Cell::new(0);
    let got = reads_of(|| {
        asked.set(asked.get() + 1);
        match asked.get() {
            1 | 2 => serde_json::json!({"busy": true}),
            _ => serde_json::json!({"session": {"reads": {"revisions": 1}}}),
        }
    });
    assert_eq!(asked.get(), 3);
    assert_eq!(got, serde_json::json!({"revisions": 1}));
}

/// `daemon status` counts what the compare caches read afresh (ryucad
/// 51.D, #1679): the first compare against HEAD reads the revision from
/// Git and lays its block out; after an edit, drawing a sheet of the
/// compare again does neither.
#[test]
fn a_daemon_counts_the_revisions_it_reads_and_lays_out() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    generated::write(&board, 1, 20);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["layout", "--block", "ch"]);
    git(&board, &["init", "-q"]);
    git(&board, &["add", "."]);
    git(&board, &["commit", "-q", "-m", "twenty"]);
    let reads = || reads_of(|| ryueda(&["daemon", "status"]));
    let first = ryueda(&["scene", "--block", "ch", "--compare", "HEAD"]);
    let read = reads();
    assert!(read["revisions"].as_u64() >= Some(1), "{read}");
    assert!(read["lay_outs"].as_u64() >= Some(1), "{read}");
    let part = first["owners"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "component")
        .unwrap()["ref"]
        .as_str()
        .unwrap()
        .to_owned();
    ryueda(&["component", "edit", &part, "--value", "22 kOhm"]);
    let read = reads();
    let sheet = first["sheet"].as_str().unwrap();
    ryueda(&[
        "scene",
        "--block",
        "ch",
        "--sheet",
        sheet,
        "--compare",
        "HEAD",
    ]);
    assert_eq!(reads(), read, "the redraw read or laid out HEAD again");
    ryueda(&["daemon", "stop"]);
}

/// Design 688's bar: the Changes tab's reads on the 10,000-occurrence
/// project after one value edit, `diff --layout` and `diff --netlist`
/// each within 2 s through a warm daemon.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_changes_reads_are_within_their_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    generated::write(&board, 100, 100);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    git(&board, &["init", "-q"]);
    git(&board, &["add", "."]);
    git(&board, &["commit", "-q", "-m", "ten thousand"]);
    ryueda(&["component", "edit", "ch/r0", "--value", "22 kOhm"]);
    for flag in ["--layout", "--netlist"] {
        let t = Instant::now();
        let d = ryueda(&["diff", flag]);
        let took = t.elapsed();
        assert!(d.to_string().contains("22 kOhm"), "{flag}");
        println!("diff {flag} over 10,000 occurrences: {took:?}");
        in_time!(took < bar(Duration::from_secs(2)), "{flag}: {took:?}");
    }
    ryueda(&["daemon", "stop"]);
}

/// Design 629's bars: the BOM of the 10,000-occurrence design through a
/// warm daemon within 50 ms; `release propose --all` of 10,000 library
/// components within 10 s and `release list` over them within 1 s; and
/// where-used over 10 checkouts within 1 s.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn boms_releases_and_where_used_are_within_their_bars() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let at = |cwd: &std::path::Path, args: &[&str]| -> serde_json::Value {
        let mut cmd = Command::cargo_bin("ryueda").unwrap();
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(cwd)
            .env("RYUEDA_RUNTIME_DIR", &run)
            .env("RYUEDA_CONFIG_DIR", dir.path().join("config"))
            .env("RYUEDA_IDLE_TIMEOUT", "120")
            .env_remove("RYUEDA_NO_DAEMON");
        for v in ryueda_parts::distributor::env_vars() {
            cmd.env_remove(v);
        }
        // No KiCad of this machine's: a scenario sets its own.
        for v in ryueda_parts::kicad::env_vars() {
            cmd.env_remove(v);
        }
        cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
        let out = cmd.args(args).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        v["result"].clone()
    };
    // The BOM, warm.
    let board = dir.path().join("board");
    generated::write(&board, 100, 100);
    at(&board, &["bom"]);
    let mut rounds = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        at(&board, &["bom"]);
        rounds.push(start.elapsed());
    }
    // The worst of five with RYUEDA_BARS=1; loose, the median (#1200,
    // #1347): v0.11.0's dry run on windows-latest had one round of
    // 817 ms where every other runner's worst was 19 to 37 ms, and the
    // same job's `diff --layout` ran faster than on main.
    let got = judged(&rounds, strict());
    println!("a 10,000-occurrence BOM through a warm daemon: {got:?} judged of five, {rounds:?}");
    in_time!(got < bar(Duration::from_millis(50)), "{rounds:?}");
    // 10,000 components released at once, then listed.
    let repo = dir.path().join("repo");
    let lib = repo.join("lib");
    generated::library(&lib, 10_000);
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q", "-b", "main"]);
    at(&lib, &["pdm", "init"]);
    git(&["add", "-A"]);
    git(&[
        "-c",
        "user.name=b",
        "-c",
        "user.email=b@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "lib",
    ]);
    let start = Instant::now();
    let v = at(&lib, &["release", "propose", "--all"]);
    let proposed = start.elapsed();
    println!("release propose --all of 10,000 components: {proposed:?}");
    assert_eq!(
        v["proposed"].as_array().unwrap().len(),
        10_000,
        "{}",
        v["refused"]
    );
    in_time!(proposed < bar(Duration::from_secs(10)), "{proposed:?}");
    git(&["add", "-A"]);
    git(&[
        "-c",
        "user.name=b",
        "-c",
        "user.email=b@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "A",
    ]);
    at(&lib, &["release", "list"]);
    let start = Instant::now();
    at(&lib, &["release", "list"]);
    let listed = start.elapsed();
    println!("release list over 10,000 released components: {listed:?}");
    in_time!(listed < bar(Duration::from_secs(1)), "{listed:?}");
    // Where-used over 10 checkouts, each a 1,000-occurrence design
    // placing the library's c00000 at working by its project ID.
    // A folder holding both, as a workspace of checkouts does, so the
    // library resolves from each (`resolve`'s fence is the nearest folder
    // with `.git`).
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    let others = dir.path().join("others");
    for k in 0..10 {
        let b = others.join(format!("b{k}"));
        generated::write(&b, 10, 100);
        generated::place_from(
            &b,
            "lib",
            "../../repo/lib",
            "fedcba9876543210fedcba9876543210",
            "c00000",
        );
    }
    let o = others.to_str().unwrap().to_owned();
    at(&lib, &["where-used", "c00000", "--in", &o]);
    let start = Instant::now();
    let v = at(&lib, &["where-used", "c00000", "--in", &o]);
    let searched = start.elapsed();
    println!("where-used over 10 checkouts: {searched:?}");
    assert_eq!(v["working"].as_array().unwrap().len(), 10, "{v}");
    // Windows walks the checkouts about 8 times slower than Linux (8 to
    // 12.7 s on hosted runners against Linux's 1 s): twice the bar there
    // until the walk is fixed (#1010).
    let windows = if cfg!(windows) { 2 } else { 1 };
    in_time!(
        searched < bar(Duration::from_secs(1)) * windows,
        "{searched:?}"
    );
    for cwd in [&board, &lib] {
        let _ = Command::cargo_bin("ryueda")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(cwd)
            .env("RYUEDA_RUNTIME_DIR", &run)
            .args(["daemon", "stop"])
            .output();
    }
}

/// Design 732's bars: the generated board (1,000 parts, 2,000 pads,
/// 2,000 tracks) loaded, shaped, connected and checked from nothing in
/// 1 s; a track write answering its DRC delta through a warm daemon in
/// 250 ms; the package exported in 1 s, in process and through a warm
/// daemon with its files written. The times include the CLI's start for
/// the write and the export.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_generated_board_checks_and_answers_a_write_within_its_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    board_gen::write(&board, &board_gen::Spec::bar());
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let t = Instant::now();
    let p = ryueda::project::Project::load(&board).unwrap();
    let c = ryueda::board::drc::check(&p, &p.boards[&id]).unwrap();
    let cold = t.elapsed();
    println!(
        "generated board: {} pads, {} tracks: loaded, shaped, connected and checked in {cold:?}",
        c.shapes.pads.len(),
        c.shapes.tracks.len()
    );
    // Spec::bar()'s copper is all on the top: its one finding is the
    // empty bottom layer (ryueda 8.A's board_layer_empty, a warning).
    let found: Vec<(ryueda::error::Code, &str)> = c
        .findings
        .iter()
        .map(|f| (f.code, f.refs[0].as_str()))
        .collect();
    assert_eq!(
        found,
        [(ryueda::error::Code::BoardLayerEmpty, "main:layer/bottom")],
        "{:?}",
        &c.findings[..c.findings.len().min(5)]
    );
    in_time!(cold < bar(Duration::from_secs(1)), "{cold:?}");
    // Design 732: the export in 1 s.
    let t = Instant::now();
    let files = ryueda::board::export::fabrication("main", "main", &c.shapes, "bar").unwrap();
    let made = t.elapsed();
    println!(
        "generated board: {} fabrication files, {} bytes, made in {made:?}",
        files.len(),
        files.iter().map(|f| f.text.len()).sum::<usize>()
    );
    in_time!(made < bar(Duration::from_secs(1)), "{made:?}");
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["board", "drc", "main"]);
    let t = Instant::now();
    let v = ryueda(&["board", "export", "main", "--out", "fab"]);
    let took = t.elapsed();
    assert!(v["files"].as_array().unwrap().len() >= 14, "{v}");
    println!("the package through a warm daemon, written: {took:?}");
    in_time!(took < bar(Duration::from_secs(1)), "{took:?}");
    let net = ryueda(&["board", "show", "main", "--pads"])["pads"][0]["net"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut worst = Duration::ZERO;
    let mut each = Vec::new();
    for i in 0..5 {
        let y = format!("{}", 1 + i);
        let t = Instant::now();
        let v = ryueda(&[
            "board",
            "track",
            "add",
            "main",
            "--net",
            &net,
            "--layer",
            "bottom",
            "--path",
            &format!("1,{y}"),
            &format!("2,{y}"),
            "--id",
            &format!("x{i}"),
        ]);
        let took = t.elapsed();
        // Each timed track reaches no pad: copper_dangling (#1388), one a
        // round, and nothing else.
        assert_eq!(v["drc"]["errors"], i + 1, "{v}");
        worst = worst.max(took);
        each.push(took);
    }
    println!(
        "a track write with its delta through a warm daemon: worst {worst:?}, median {:?}, rounds {each:?}",
        judged(&each, false)
    );
    // Design 924 (ryueda 7.E): 25 ms, edited in place (design 732's was
    // 250). Unmet and accepted in 7.E (38.8 ms on a quiet box): the same
    // per-write floors as the scale board's. The worst of five with
    // RYUEDA_BARS=1. Off a quiet machine it is recorded, not asserted,
    // like the scale board's in1 plane (question 1428, design 1050): on
    // windows-latest its median missed even the loose 250 ms (#1191).
    recorded_over(&each, Duration::from_millis(25), "#1126 to #1130");
    ryueda(&["daemon", "stop"]);
}

/// Design 1360's bar (ryueda 16.A): `Spec::bar()`'s board with 64 scoped
/// rules (by part, by layer and kind, on planes or pours since 16.C, and
/// pair rules by kind),
/// inert, checked cold within 1.2 times the same board without them (the
/// best of three each), and a track write's delta through a warm daemon
/// within 5 ms of the plain board's (ten times that without
/// `RYUEDA_BARS=1`): the median difference of [`PAIRS`] writes made to the
/// two in turn (ryueda 27.B, #2124).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn scoped_rules_cost_little() {
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let board_of = |scoped: bool| {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        std::fs::create_dir_all(&board).unwrap();
        let spec = board_gen::Spec {
            scoped_many: scoped,
            ..board_gen::Spec::bar()
        };
        board_gen::write(&board, &spec);
        board_gen::age(&board);
        git(&board, &["init", "-q"]);
        dir
    };
    let cold = |dir: &Path| {
        let board = dir.join("board");
        // Every round of five, kept (#1801): the bar is judged on their
        // medians, and the rounds are printed.
        (0..5)
            .map(|_| {
                let t = Instant::now();
                let p = ryueda::project::Project::load(&board).unwrap();
                let c = ryueda::board::drc::check(&p, &p.boards[&id]).unwrap();
                assert!(
                    c.errors() == 0,
                    "{:?}",
                    &c.findings[..c.findings.len().min(5)]
                );
                t.elapsed()
            })
            .collect::<Vec<_>>()
    };
    let median = |rounds: &[Duration]| {
        let mut r = rounds.to_vec();
        r.sort();
        r[r.len() / 2]
    };
    // The `i`th track write and its delta, asked of a board's warm daemon.
    let write = |ryueda: &dyn Fn(&[&str]) -> serde_json::Value, net: &str, i: usize| {
        let y = format!("{}", 1 + i);
        let t = Instant::now();
        let v = ryueda(&[
            "board",
            "track",
            "add",
            "main",
            "--net",
            net,
            "--layer",
            "bottom",
            "--path",
            &format!("1,{y}"),
            &format!("2,{y}"),
            "--id",
            &format!("x{i}"),
        ]);
        let took = t.elapsed();
        assert_eq!(v["drc"]["errors"], i + 1, "{v}");
        took
    };
    let (plain, scoped) = (board_of(false), board_of(true));
    // ryueda 16.E: the scoped board carries its rooms and part classes,
    // so the bar measures them.
    {
        let p = ryueda::project::Project::load(&scoped.path().join("board")).unwrap();
        let b = &p.boards[&id];
        assert_eq!(b.rooms.len(), 8);
        assert!(
            b.rooms
                .values()
                .all(|r| r.item.is_ok() && r.faults.is_empty())
        );
        let loaded = b.rules.as_ref().unwrap();
        assert!(loaded.faults.is_empty(), "{:?}", loaded.faults);
        let rules = loaded.item.as_ref().unwrap();
        assert_eq!(rules.part_classes.len(), 16);
        assert!(rules.defaults.component_spacing.is_some());
    }
    let (pr, sr) = (cold(plain.path()), cold(scoped.path()));
    let (pc, sc) = (median(&pr), median(&sr));
    println!(
        "Spec::bar() checked cold, medians of five: {pc:?} plain, {sc:?} with 64 scoped rules, 16 part classes, 8 rooms and a spacing matrix"
    );
    println!("cold rounds: plain {pr:?}, scoped {sr:?}");
    // One write to each in turn, each first every other time, so what else
    // the machine does falls on both.
    let paths = [plain.path(), scoped.path()].map(|d| (d.join("board"), d.join("run"), d));
    let [on_plain, on_scoped] = [0, 1].map(|k| {
        let (board, run, dir) = &paths[k];
        warm(board, run, dir)
    });
    let nets = [&on_plain, &on_scoped].map(|ryueda| {
        ryueda(&["board", "drc", "main"]);
        ryueda(&["board", "show", "main", "--pads"])["pads"][0]["net"]
            .as_str()
            .unwrap()
            .to_owned()
    });
    let pairs: Vec<(Duration, Duration)> = (0..PAIRS)
        .map(|i| {
            if i % 2 == 0 {
                let p = write(&on_plain, &nets[0], i);
                (p, write(&on_scoped, &nets[1], i))
            } else {
                let s = write(&on_scoped, &nets[1], i);
                (write(&on_plain, &nets[0], i), s)
            }
        })
        .collect();
    on_plain(&["daemon", "stop"]);
    on_scoped(&["daemon", "stop"]);
    let more = paired(&pairs);
    let worst = |of: fn(&(Duration, Duration)) -> Duration| pairs.iter().map(of).max().unwrap();
    println!(
        "a track write with its delta, {PAIRS} pairs: {more:.2} ms more scoped at the median; worst {:?} plain, {:?} scoped (pairs {pairs:?})",
        worst(|p| p.0),
        worst(|p| p.1)
    );
    // A ratio: both sides run on the same machine, so it isn't loosened
    // ten times off a quiet one, only given 10 ms of noise.
    let linux = cfg!(target_os = "linux");
    let cold = scoped_judged(
        "a cold check",
        pc,
        sc,
        1.2,
        Duration::from_millis(10),
        linux,
    );
    let limit = if strict() { 5.0 } else { 50.0 };
    let write = pairs_judged("a track write", more, limit, linux);
    for line in cold.into_iter().chain(write) {
        println!("{line}");
    }
}

/// How many writes the scoped bar compares.
const PAIRS: usize = 15;

/// By how many milliseconds the second of each pair is slower, at the
/// median of the pairs (ryueda 27.B, #2124). The worst of five of each
/// side, compared, said which side the machine stalled.
fn paired(pairs: &[(Duration, Duration)]) -> f64 {
    let mut more: Vec<f64> = (pairs.iter())
        .map(|(a, b)| (b.as_secs_f64() - a.as_secs_f64()) * 1e3)
        .collect();
    more.sort_by(f64::total_cmp);
    more[more.len() / 2]
}

/// The scoped bar's writes: `more` milliseconds ([`paired`]) within
/// `limit`. Asserted on Linux and printed elsewhere, as [`scoped_judged`].
fn pairs_judged(what: &str, more: f64, limit: f64, linux: bool) -> Option<String> {
    let says = format!("{what}: {more:.2} ms more scoped than plain ({limit} ms)");
    if linux {
        assert!(more <= limit, "{says}");
        return None;
    }
    Some(format!(
        "  indicative, not asserted off Linux: {says}, {}; judged on Linux, #1801",
        if more <= limit { "met" } else { "missed" }
    ))
}

#[test]
fn the_scoped_writes_are_judged_by_their_median_pair() {
    let ms = Duration::from_millis;
    let pairs = |more: u64| -> Vec<(Duration, Duration)> {
        (0..15).map(|i| (ms(10 + i), ms(10 + i + more))).collect()
    };
    let judge = |p: &[(Duration, Duration)]| {
        std::panic::catch_unwind(|| pairs_judged("a write", paired(p), 5.0, true)).is_ok()
    };
    assert!(judge(&pairs(4)));
    assert!(!judge(&pairs(6)));
    // One stall, on either side, changes neither.
    for (more, met) in [(4, true), (6, false)] {
        let mut p = pairs(more);
        p[3].1 += ms(200);
        assert_eq!(judge(&p), met);
        p[3].0 += ms(400);
        assert_eq!(judge(&p), met);
    }
    // Faster scoped than plain is met, and off Linux a miss is printed.
    assert!(judge(&[(ms(9), ms(3))]));
    let line = pairs_judged("a write", 6.0, 5.0, false).unwrap();
    assert!(line.contains("missed"), "{line}");
}

/// The scoped rules' bar (#1801): `scoped` within `ratio` of `plain` plus
/// `allowance`. Asserted on Linux, printed elsewhere as indicative (the
/// standing ruling on per-write session bars: hosted macOS runners are
/// too noisy to judge them). Returns the line to print, if any.
fn scoped_judged(
    what: &str,
    plain: Duration,
    scoped: Duration,
    ratio: f64,
    allowance: Duration,
    linux: bool,
) -> Option<String> {
    let met = scoped.as_secs_f64() <= plain.as_secs_f64() * ratio + allowance.as_secs_f64();
    if linux {
        assert!(
            met,
            "{what}: {scoped:?} scoped against {plain:?} plain (x{ratio} + {allowance:?})"
        );
        None
    } else {
        Some(format!(
            "  indicative, not asserted off Linux: {what} {scoped:?} scoped against {plain:?} plain \
             (x{ratio} + {allowance:?}, {}; judged on Linux, #1801)",
            if met { "met" } else { "missed" }
        ))
    }
}

#[test]
fn the_scoped_bar_is_asserted_on_linux_and_printed_elsewhere() {
    let (plain, slow) = (Duration::from_millis(100), Duration::from_millis(200));
    let ms = Duration::from_millis(10);
    let line = scoped_judged("a cold check", plain, slow, 1.2, ms, false).unwrap();
    assert!(
        line.contains("indicative") && line.contains("missed"),
        "{line}"
    );
    assert_eq!(
        scoped_judged("a cold check", plain, plain, 1.2, ms, true),
        None
    );
    assert!(
        std::panic::catch_unwind(|| scoped_judged("a cold check", plain, slow, 1.2, ms, true))
            .is_err()
    );
}

/// Design 1360's creepage bar (ryueda 16.F, plan 1664 Task 28):
/// `Spec::bar()`'s 1,000 parts with ten high-voltage nets, one a
/// channel, each held to 2.5 mm of creepage from every other net, checked
/// cold under 500 ms (the best of three; ten times that loose). The pads
/// beside each HV net's are 0.4 mm away, so every HV net is judged and
/// found.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn ten_hv_nets_creepage_under_its_bar() {
    let code = ryueda::error::Code::DrcCreepage;
    ten_hv_nets(
        "creepage",
        ("creepage_nm", 2_500_000),
        code,
        board_gen::Spec::bar(),
    );
}

/// The same for the clearance between layers (ryueda 16.K, #2383), held to
/// creepage's bar: 3.5 mm through the board, which its whole height is
/// under, so every HV net is judged against all that passes it (rows are
/// 3 mm apart), with every fourth part and its tracks on the bottom.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn ten_hv_nets_layer_clearance_under_its_bar() {
    let code = ryueda::error::Code::DrcLayerClearance;
    let spec = board_gen::Spec {
        bottom_every: 4,
        ..board_gen::Spec::bar()
    };
    ten_hv_nets(
        "layer clearance",
        ("layer_clearance_nm", 3_500_000),
        code,
        spec,
    );
}

fn ten_hv_nets(
    what: &str,
    (key, nm): (&str, i64),
    code: ryueda::error::Code,
    spec: board_gen::Spec,
) {
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let mut scoped = serde_json::json!({});
    for k in 0..10 {
        scoped[format!("hv{k}")] = serde_json::json!({"priority": k,
            "scope": {"net": format!("c{k}/n50")}, "set": {key: nm}});
    }
    let spec = board_gen::Spec {
        rules: Some(serde_json::json!({"scoped": scoped})),
        ..spec
    };
    let dir = tempfile::tempdir().unwrap();
    board_gen::write(dir.path(), &spec);
    let p = ryueda::project::Project::load(dir.path()).unwrap();
    let mut rounds = Vec::new();
    let mut hv = std::collections::BTreeSet::new();
    for _ in 0..3 {
        let t = Instant::now();
        let c = ryueda::board::drc::check(&p, &p.boards[&id]).unwrap();
        rounds.push(t.elapsed());
        hv = c
            .findings
            .iter()
            .filter(|f| f.code == code)
            .flat_map(|f| f.details["nets"].as_array().cloned().unwrap_or_default())
            .filter_map(|n| {
                n.as_str()
                    .filter(|n| n.ends_with("/n50"))
                    .map(str::to_owned)
            })
            .collect();
    }
    let best = *rounds.iter().min().unwrap();
    println!("ten HV nets' {what} on Spec::bar(), checked cold: {best:?} (rounds {rounds:?})");
    assert_eq!(hv.len(), 10, "{hv:?}");
    in_time!(best < bar(Duration::from_millis(500)), "{best:?}");
}

/// `Spec::bar()`'s 1,000 parts bare, and with every pad a test point (so
/// every net holds two), a style judging each (size, spacing, to a part, to
/// the edge, the grid), one required and two at most.
fn testpoint_boards() -> [(tempfile::TempDir, ryueda::project::Project); 2] {
    let rules = serde_json::json!({"defaults": {
        "testpoint_pads": {"part": "R*"},
        "testpoint": {"size_min_nm": 100_000, "spacing_min_nm": 200_000,
            "to_part_min_nm": 100_000, "to_edge_min_nm": 100_000, "grid_nm": 1_000},
        "testpoint_required": "one",
        "testpoint_max": 2}});
    let boards = [None, Some(rules)].map(|rules| {
        let spec = board_gen::Spec {
            rules,
            ..board_gen::Spec::bar()
        };
        let dir = tempfile::tempdir().unwrap();
        board_gen::write(dir.path(), &spec);
        let p = ryueda::project::Project::load(dir.path()).unwrap();
        (dir, p)
    });
    // Each is what its name says: 2,000 test points, and none on the bare
    // board.
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let count = |p: &ryueda::project::Project| {
        let s = ryueda::board::shapes::build(p, &p.boards[&id]).unwrap();
        let rules = ryueda::board::rules::of(p, &p.boards[&id]).unwrap();
        ryueda::board::testpoint::testpoints(&s, "board", &rules).len()
    };
    assert_eq!(count(&boards[0].1), 0);
    assert_eq!(count(&boards[1].1), 2_000);
    boards
}

/// How long `p`'s board takes to check: it has no error, and meets its test
/// point style everywhere.
fn clean_check(p: &ryueda::project::Project) -> Duration {
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let t = Instant::now();
    let c = ryueda::board::drc::check(p, &p.boards[&id]).unwrap();
    let took = t.elapsed();
    assert_eq!(
        c.errors(),
        0,
        "{:?}",
        &c.findings[..c.findings.len().min(5)]
    );
    let style = c
        .findings
        .iter()
        .filter(|f| f.code == ryueda::error::Code::TestpointStyle)
        .count();
    assert_eq!(style, 0, "the style is met everywhere");
    took
}

/// What the bar below checks besides its time, which full.yml runs: it
/// skips the bar (#2329).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn testpoints_at_scale_check_clean() {
    for (_dir, p) in &testpoint_boards() {
        clean_check(p);
    }
}

/// ryueda 16.G's test point bar (plan 1701 Task 15): a board with 2,000
/// test points under a style ([`testpoint_boards`]), checked (the best of
/// five, taken in turn with the bare board's) within 1.2 times the bare
/// board and 10 ms: a ratio on one machine, so not loosened. Strict on
/// bars.yml; full.yml skips it (#2329).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn testpoints_at_scale_under_their_bar() {
    let [(_bd, bare_p), (_td, tp_p)] = testpoint_boards();
    // Rounds taken in turn, so a busy moment (other bars run beside this
    // one) falls on both sides alike; the best of five each.
    let (mut bare_rounds, mut tp_rounds) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        bare_rounds.push(clean_check(&bare_p));
        tp_rounds.push(clean_check(&tp_p));
    }
    let bare = *bare_rounds.iter().min().unwrap();
    let tp = *tp_rounds.iter().min().unwrap();
    println!(
        "Spec::bar() checked cold: {bare:?} bare, {tp:?} with 2,000 test points under a style (rounds {bare_rounds:?}, {tp_rounds:?})"
    );
    assert!(
        tp.as_secs_f64() <= bare.as_secs_f64() * 1.2 + 0.010,
        "{tp:?} against {bare:?}"
    );
}

/// Each stage's times in a `RYUEDA_PROFILE` file (`ryueda profile <stage>
/// <ms>` lines), in order.
fn stages(path: &Path) -> BTreeMap<String, Vec<Duration>> {
    let mut out: BTreeMap<String, Vec<Duration>> = BTreeMap::new();
    for line in std::fs::read_to_string(path).unwrap_or_default().lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        if let ["ryueda", "profile", name, ms] = w.as_slice()
            && let Ok(ms) = ms.parse::<f64>()
        {
            out.entry((*name).to_owned())
                .or_default()
                .push(Duration::from_secs_f64(ms / 1e3));
        }
    }
    out
}

/// Board lint's bars (ryueda 16.H, design 1360 phase 13) on
/// `Spec::bar()`'s 1,000 parts and 2,000 tracks: linted cold, its rules
/// and its pricing (the fills' necks among them) take under 250 ms; and
/// of a track write through a warm daemon, its lint (the rules judged
/// again, the lint before and the delta) under 10 ms, as [`judged`] judges five.
/// Both are the sum of the `lint.*` stages, whose rules run beside each
/// other, so they are never under what lint adds to the request.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn lint_at_scale_under_its_bars() {
    lint_bars("Spec::bar()", |_| {});
}

/// The same bars (ryueda 16.I) with 64 preferences by scope and 20 rules
/// of the project's own, every requirement a board rule makes among them;
/// each rule finds something, or is timed finding nothing.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn customised_lint_at_scale_under_its_bars() {
    lint_bars(
        "Spec::bar() with 64 scoped preferences and 20 rules",
        customise,
    );
}

/// 64 scoped preferences and 20 board rules written into a board's
/// project.
fn customise(board: &Path) {
    use ryueda::board::lint::RULES;
    use serde_json::json;
    let scopes = |k: usize| match k % 4 {
        0 => json!({"part": format!("R{}*", k % 9 + 1)}),
        1 => json!({"not": {"part": format!("R{}*", k % 9 + 1)}}),
        2 => json!({"side": "top"}),
        _ => json!({"all": [{"side": "top"}, {"part": "R*"}]}),
    };
    let mut scoped = serde_json::Map::new();
    let each = RULES
        .iter()
        .flat_map(|r| r.params.iter().map(move |p| (r, p)));
    for (k, (r, p)) in each.cycle().enumerate().take(4_000) {
        if scoped.len() == 64 {
            break;
        }
        // Weights by scope, and thresholds at their defaults: as much to
        // decide, with the findings the plain bar has.
        let mut one = json!({"priority": scoped.len() + 1, "rule": r.code(), "scope": scopes(k)});
        if k % 2 == 0 {
            one["params"][p.name] = json!(p.default);
        } else {
            one["weight"] = json!(r.rule.weight);
        }
        let prefs = json!({"scoped": {"s": one}});
        let prefs: ryueda::board::lint::Prefs = serde_json::from_value(prefs).unwrap();
        if prefs.check("lint.json").is_empty() {
            scoped.insert(format!("s{k}"), one);
        }
    }
    assert_eq!(scoped.len(), 64);
    let v = json!({"kind": ryueda::board::lint::KIND, "format": ryueda::board::lint::FORMAT,
                   "scoped": scoped});
    let path = board.join("boards/main/lint.json");
    std::fs::write(path, ryueda::canonical::to_string(&v)).unwrap();
    let (part, net, silk) = (
        json!({"all": [{"kind": "part"}, {"part": "R*"}]}),
        json!({"kind": "net"}),
        json!({"kind": "silk"}),
    );
    let near = json!({"part": "R1"});
    let forms = [
        (
            &part,
            json!({"distance": {"of": near, "max": "20mm", "by": "edge"}}),
        ),
        (
            &part,
            json!({"distance": {"of": {"part": "R1*"}, "min": "1mm", "by": "centre"}}),
        ),
        (&part, json!({"rotation": [0, 180]})),
        (&part, json!({"on_side": "top"})),
        (
            &part,
            json!({"lined_up": {"with": near, "axis": "x", "within": "5mm"}}),
        ),
        (&part, json!({"board_edge": {"min": "3mm"}})),
        (&net, json!({"vias": {"max": 0}})),
        (&net, json!({"length_ratio": {"max": 1300}})),
        (&net, json!({"corners": {"max": 2}})),
        (&silk, json!({"text_height": {"min": "1mm"}})),
    ];
    std::fs::create_dir_all(board.join("rules")).unwrap();
    for (k, (select, require)) in forms.iter().cycle().take(20).enumerate() {
        let v = json!({"kind": "ryueda.rule", "format": 2, "id": format!("u{k}"),
            "what": "A bar's rule", "select": select, "require": require});
        let path = board.join(format!("rules/u{k}.json"));
        std::fs::write(path, ryueda::canonical::to_string(&v)).unwrap();
    }
}

/// `name`'s board, `set` up, linted cold and after a track's write.
fn lint_bars(name: &str, set: fn(&Path)) {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    // A quarter of the connections by vias, designators shown: more for
    // lint to judge.
    let spec = board_gen::Spec {
        via_every: 4,
        designators: true,
        ..board_gen::Spec::bar()
    };
    board_gen::write(&board, &spec);
    set(&board);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let profile = dir.path().join("profile.txt");
    let run = dir.path().join("run");
    let ryueda = warm_with(
        &board,
        &run,
        dir.path(),
        vec![
            (
                "RYUEDA_PROFILE".to_owned(),
                profile.to_string_lossy().into_owned(),
            ),
            // One thread, so a stage is its rule's own work: on more, a
            // rule waiting in the pool runs other rules' work on its clock.
            ("RAYON_NUM_THREADS".to_owned(), "1".to_owned()),
        ],
    );
    // What lint's stages took since the last ask, and each stage's share.
    let spent = || {
        let st = stages(&profile);
        std::fs::write(&profile, "").unwrap();
        let lint: BTreeMap<String, Duration> = st
            .into_iter()
            .filter(|(k, _)| k.starts_with("lint."))
            .map(|(k, v)| (k, v.iter().sum()))
            .collect();
        assert!(!lint.is_empty(), "no lint stage ran");
        (lint.values().sum::<Duration>(), lint)
    };
    let l = ryueda(&["board", "lint", "main"]);
    let (cold, by) = spent();
    let found = l["findings"].as_array().unwrap().len();
    println!("{name} linted cold: {cold:?} of lint, {found} findings ({by:?})");
    assert!(found > 0, "lint found nothing to time: {l}");
    if board.join("rules").is_dir() {
        let own = l["findings"].as_array().unwrap().iter();
        let own = own.filter(|f| f["code"] == "lint_rule").count();
        assert!(own > 100, "the rules found {own}");
    }
    in_time!(cold < bar(Duration::from_millis(250)), "{cold:?}: {by:?}");
    let net = ryueda(&["board", "show", "main", "--pads"])["pads"][0]["net"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut rounds = Vec::new();
    let mut last = BTreeMap::new();
    for i in 0..5 {
        std::fs::write(&profile, "").unwrap();
        let y = format!("{}", 1 + i);
        let v = ryueda(&[
            "board",
            "track",
            "add",
            "main",
            "--net",
            &net,
            "--layer",
            "bottom",
            "--path",
            &format!("1,{y}"),
            &format!("2,{y}"),
            "--id",
            &format!("x{i}"),
            "--allow-errors",
        ]);
        let (took, by) = spent();
        assert!(v["lint"]["score"].is_u64(), "{v}");
        rounds.push(took);
        last = by;
    }
    ryueda(&["daemon", "stop"]);
    let write = judged(&rounds, strict());
    println!("{name}, a track write's lint: {write:?} (rounds {rounds:?}; the last {last:?})");
    in_time!(
        write < bar(Duration::from_millis(10)),
        "{rounds:?}: {last:?}"
    );
}

#[test]
fn stages_are_read_from_a_profile() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("p.txt");
    std::fs::write(
        &f,
        "ryueda profile proposed 1.500\nryueda profile live.pieces 2.000\nnoise\nryueda profile proposed 0.250\n",
    )
    .unwrap();
    let st = stages(&f);
    assert_eq!(
        st["proposed"],
        [Duration::from_micros(1_500), Duration::from_micros(250)]
    );
    assert_eq!(st["live.pieces"], [Duration::from_millis(2)]);
    assert!(stages(&d.path().join("none")).is_empty());
}

/// Where a write's check goes on `Spec::scale()`, rule by rule: a track's
/// writes through a daemon of one thread, whose stages are their rules'
/// own work whatever else the pool holds. Printed, never judged: it says
/// which rule a missed `live.check` bar is made of, with the DRC rules
/// beside lint's as the yardstick of the machine.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_scale_boards_write_rule_by_rule() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec::scale();
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let profile = dir.path().join("profile.txt");
    let run = dir.path().join("run");
    let ryueda = warm_with(
        &board,
        &run,
        dir.path(),
        vec![
            (
                "RYUEDA_PROFILE".to_owned(),
                profile.to_string_lossy().into_owned(),
            ),
            ("RAYON_NUM_THREADS".to_owned(), "1".to_owned()),
        ],
    );
    ryueda(&["board", "drc", "main"]);
    let pads = ryueda(&["board", "show", "main", "--pads"])["pads"].clone();
    let p = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["occurrence"] == spec.occurrence(1) && x["number"] == "2")
        .unwrap();
    let net = p["net"].as_str().unwrap();
    let (x, y) = (p["at"][0].as_i64().unwrap(), p["at"][1].as_i64().unwrap());
    let mm = |v: i64| format!("{}", v as f64 / 1e6);
    std::fs::write(&profile, "").unwrap();
    for i in 0..5 {
        let y = mm(y + (i + 1) * 60_000);
        ryueda(&[
            "board",
            "track",
            "add",
            "main",
            "--net",
            net,
            "--layer",
            "top",
            "--path",
            &format!("{},{y}", mm(x)),
            &format!("{},{y}", mm(x + 300_000)),
            "--id",
            &format!("x{i}"),
        ]);
    }
    let mut by: Vec<(Duration, String)> = stages(&profile)
        .into_iter()
        .filter(|(n, _)| {
            ["rule.", "lint.", "pcb.", "copper.", "check.", "live."]
                .iter()
                .any(|p| n.starts_with(p))
        })
        .map(|(n, v)| (judged(&v, false), n))
        .collect();
    ryueda(&["daemon", "stop"]);
    by.sort_by(|a, b| b.cmp(a));
    let sum = |p: &str| -> Duration {
        by.iter()
            .filter(|(_, n)| n.starts_with(p))
            .map(|(t, _)| *t)
            .sum()
    };
    println!(
        "scale board, one thread, a track write's rules, median of five: DRC's {:?}, lint's {:?}",
        sum("rule."),
        sum("lint.")
    );
    for (t, n) in by.iter().filter(|(t, _)| *t >= Duration::from_micros(20)) {
        println!("  {n} {:.3} ms", t.as_secs_f64() * 1e3);
    }
    assert!(by.iter().any(|(_, n)| n == "lint.placement"), "{by:?}");
}

/// ryueda 25.A's bar (#2055): the scale board with every via leaving
/// unused copper out (`remove_keep_ends`), through a warm daemon. A hole
/// written off the board reaches no copper, so it is edited in place, every
/// pour kept and flash's verdicts reused: each within 150 ms (strict, the
/// median of five loose, as the plain board's track writes). Then five top
/// track writes, held as the plain board's. No write assembles the board
/// whole: that holds loose too, so CI catches the regression every run.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_flashing_scale_boards_writes_are_within_their_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec::scale_flashing();
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let profile = dir.path().join("profile.txt");
    let ryueda = warm_with(
        &board,
        &run,
        dir.path(),
        vec![(
            "RYUEDA_PROFILE".to_owned(),
            profile.to_string_lossy().into_owned(),
        )],
    );
    ryueda(&["board", "drc", "main"]);
    // Each round's stages: what the bar prints and the asserts read.
    let shown = [
        "live.assemble",
        "live.assemble_whole",
        "assemble.flash",
        "assemble.pours",
        "rule.splits",
    ];
    let round = |what: &str, i: usize| {
        let st = stages(&profile);
        assert!(
            !st.contains_key("live.assemble_whole"),
            "{what} {i} assembled the flashing board whole: {st:?}"
        );
        let kept = st.get("pour.kept").map_or(0, Vec::len);
        let line: Vec<String> = shown
            .iter()
            .filter_map(|n| {
                st.get(*n)
                    .map(|v| format!("{n} {:?}", v.iter().max().unwrap()))
            })
            .collect();
        println!(
            "flashing scale board: {what} {i}: {}, pour.kept {kept}",
            line.join(", ")
        );
        std::fs::write(&profile, "").unwrap();
    };
    std::fs::write(&profile, "").unwrap();
    let mut each = Vec::new();
    for i in 0..5 {
        let t = Instant::now();
        ryueda(&[
            "board",
            "hole",
            "add",
            "main",
            "--at",
            &format!("-900,-90{i}"),
            "--drill",
            "1",
            "--allow-errors",
        ]);
        each.push(t.elapsed());
        round("off-board hole write", i);
    }
    println!(
        "flashing scale board: an off-board hole write: median {:?}, rounds {each:?}",
        judged(&each, false)
    );
    held_over(&each, Duration::from_millis(150), "#2055");
    // Five top track writes, as the plain board's.
    let pads = ryueda(&["board", "show", "main", "--pads"])["pads"].clone();
    let p1 = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["occurrence"] == spec.occurrence(1).as_str() && x["number"] == "2")
        .cloned()
        .unwrap();
    let net = p1["net"].as_str().unwrap().to_owned();
    let (x, y) = (p1["at"][0].as_i64().unwrap(), p1["at"][1].as_i64().unwrap());
    let mm = |v: i64| format!("{}", v as f64 / 1e6);
    let mut each = Vec::new();
    for i in 0..5 {
        let dy = (i + 1) * 60_000;
        let t = Instant::now();
        ryueda(&[
            "board",
            "track",
            "add",
            "main",
            "--net",
            &net,
            "--layer",
            "top",
            "--path",
            &format!("{},{}", mm(x), mm(y + dy)),
            &format!("{},{}", mm(x + 300_000), mm(y + dy)),
            "--id",
            &format!("x{i}"),
            "--allow-errors",
        ]);
        each.push(t.elapsed());
        round("top track write", i as usize);
    }
    println!(
        "flashing scale board: a top track write: median {:?}, rounds {each:?}",
        judged(&each, false)
    );
    recorded_over(&each, Duration::from_millis(150), "#2055, #1200");
}

/// Design 924's continuous-DRC bars (ryueda 7.E) on `Spec::scale()`:
/// 5,000 parts, 4 layers, two inner planes and two outer pours. From
/// nothing, loaded and checked (fills included) in 3 s; through a warm
/// daemon, a track on the top pour (refilled) with its delta in 150 ms,
/// and a part on the `in1` plane's net moved in 250 ms; the `in1` plane
/// filled alone in 500 ms. The owner accepted all four as unmet in 7.E
/// ([`accepted_of`]): the booleans are #1112, the per-write floors #1126 to
/// #1130. Every one follows the runner's cores (each fill is parallel
/// over tiles), so off a quiet machine they are only recorded (#1200):
/// the cold check and the plane alone by [`recorded`], the two warm
/// writes on their median by [`recorded_over`].
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_scale_board_is_checked_and_edited_within_its_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec::scale();
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let t = Instant::now();
    let p = ryueda::project::Project::load(&board).unwrap();
    let c = ryueda::board::drc::check(&p, &p.boards[&id]).unwrap();
    let cold = t.elapsed();
    println!(
        "scale board: {} pads, {} tracks, {} pours: loaded, shaped, filled, connected and checked in {cold:?}",
        c.shapes.pads.len(),
        c.shapes.tracks.len(),
        c.shapes.pours.len()
    );
    // Loaded, shaped, filled, connected and checked in parallel, so its
    // time follows the runner's cores like the plane's: 41.0 s on
    // v0.10.0-pre.1's 4-core ubuntu-latest, 24.6 s on windows-latest.
    recorded(cold, Duration::from_secs(3), "#1112, #1200");
    // The in1 plane alone, on shapes already built.
    let rules = ryueda::board::rules::of(&p, &p.boards[&id]).unwrap();
    let file = p.boards[&id].board.item.as_ref().unwrap();
    let preset = ryueda::board::preset::resolve(&p, &file.preset).unwrap();
    let in1: Vec<(ryueda::id::Id, ryueda::board::pour::Pour)> = p.boards[&id]
        .pours
        .iter()
        .filter_map(|(k, l)| Some((k.clone(), l.item.as_ref().ok()?.clone())))
        .filter(|(_, x)| x.layer == ryueda::board::file::CopperLayer::Inner(1))
        .collect();
    let t = Instant::now();
    let f = ryueda::board::pour::fill_all(&in1, &c.shapes, &rules, &preset, &[]);
    let plane = t.elapsed();
    println!(
        "scale board: the in1 plane, {} regions, filled in {plane:?}",
        f[0].regions.len()
    );
    recorded(plane, Duration::from_millis(500), "#1112, #1200");
    // Through a warm daemon, its stages timed (ryueda 21.B's budgets).
    let run = dir.path().join("run");
    let profile = dir.path().join("profile.txt");
    let ryueda = warm_with(
        &board,
        &run,
        dir.path(),
        vec![(
            "RYUEDA_PROFILE".to_owned(),
            profile.to_string_lossy().into_owned(),
        )],
    );
    ryueda(&["board", "drc", "main"]);
    let pads = ryueda(&["board", "show", "main", "--pads"])["pads"].clone();
    let pad = |occ: &str, n: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["occurrence"] == occ && x["number"] == n)
            .cloned()
            .unwrap()
    };
    // Connection 1's net, on the top pour round the first row.
    let p1 = pad(&spec.occurrence(1), "2");
    let net = p1["net"].as_str().unwrap().to_owned();
    let (x, y) = (p1["at"][0].as_i64().unwrap(), p1["at"][1].as_i64().unwrap());
    let mm = |v: i64| format!("{}", v as f64 / 1e6);
    let mut worst = Duration::ZERO;
    let mut each = Vec::new();
    // Only the track writes' stages.
    std::fs::write(&profile, "").unwrap();
    for i in 0..5 {
        // ryueda 16.B: each on the pad it leaves. At 0.5 mm the fifth
        // stopped 65 µm short of the pad's mask opening, which mask
        // clearance now judges for copper of the pad's own net too.
        let dy = (i + 1) * 60_000;
        let t = Instant::now();
        ryueda(&[
            "board",
            "track",
            "add",
            "main",
            "--net",
            &net,
            "--layer",
            "top",
            "--path",
            &format!("{},{}", mm(x), mm(y + dy)),
            &format!("{},{}", mm(x + 300_000), mm(y + dy)),
            "--id",
            &format!("x{i}"),
        ]);
        let took = t.elapsed();
        worst = worst.max(took);
        each.push(took);
    }
    println!(
        "scale board: a top track write, its pour refilled, with its delta: worst {worst:?}, median {:?}, rounds {each:?}",
        judged(&each, false)
    );
    // The worst of five with RYUEDA_BARS=1; loose, the median, recorded
    // only: the pour's refill follows the runner's cores (#1200).
    recorded_over(
        &each,
        Duration::from_millis(150),
        "#1126 to #1130, #1112, #1200",
    );
    // Design 1374's budgets for 21.B on the same five writes: the project
    // carried in 5 ms, the pieces in 10 ms, and the design flattened by
    // none of them (#1126, #1128).
    let st = stages(&profile);
    let worst_of = |name: &str| {
        let v = st.get(name).cloned().unwrap_or_default();
        assert!(v.len() >= 5, "{name}: {v:?}");
        v.into_iter().max().unwrap()
    };
    // Where a write's check goes: every rule's stage, lint's among them.
    let mut by: Vec<(Duration, &str)> = st
        .iter()
        .filter(|(n, _)| {
            ["drc.", "lint.", "check.", "copper."]
                .iter()
                .any(|p| n.starts_with(p))
        })
        .map(|(n, v)| (*v.iter().max().unwrap(), n.as_str()))
        .collect();
    by.sort_by(|a, b| b.cmp(a));
    println!(
        "scale board: a track write's check, its worst stages: {:?}",
        &by[..by.len().min(16)]
    );
    let (proposed, pieces) = (worst_of("proposed"), worst_of("live.pieces"));
    println!(
        "scale board: a track write's stages: proposed worst {proposed:?}, live.pieces worst {pieces:?}"
    );
    assert!(
        !st.contains_key("netlist.flatten"),
        "a board write flattened the design: {:?}",
        st.get("netlist.flatten")
    );
    in_time!(
        proposed < bar(Duration::from_millis(5)),
        "proposed {proposed:?}"
    );
    in_time!(
        pieces < bar(Duration::from_millis(10)),
        "live.pieces {pieces:?}"
    );
    // Design 1374's budgets for 21.C on the same writes: the check
    // (below), the compare within 5 ms, and the shapes concatenated and the
    // layout's items built under 5 ms each (#1127, #1129, #1130).
    let (check, compare) = (worst_of("live.check"), worst_of("apply.compare"));
    let (concat, build) = (worst_of("assemble.concat"), worst_of("apply.build"));
    println!(
        "scale board: a track write's stages: live.check worst {check:?}, apply.compare worst {compare:?}, assemble.concat worst {concat:?}, apply.build worst {build:?}"
    );
    // Design 1374's 30 ms, raised to 35 by the owner when board lint joined
    // the check (ryueda 16.H): in bars run 52270648657, on a calm runner, the
    // worst write of three rounds took 27.6, 29.1 and 27.9 ms on main and
    // 32.0, 29.2 and 30.3 ms with lint. #2192 brings it back to 30.
    in_time!(
        check <= bar(Duration::from_millis(35)),
        "live.check {check:?}"
    );
    in_time!(
        compare <= bar(Duration::from_millis(5)),
        "apply.compare {compare:?}"
    );
    in_time!(
        concat < bar(Duration::from_millis(5)),
        "assemble.concat {concat:?}"
    );
    in_time!(
        build < bar(Duration::from_millis(5)),
        "apply.build {build:?}"
    );
    // Part 4, on the in1 plane's net, moved a little.
    let occ4 = spec.occurrence(4);
    let refdes = ryueda(&["board", "show", "main"])["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["reference"] == occ4.as_str())
        .and_then(|o| o["refdes"].as_str().map(str::to_owned))
        .unwrap_or(occ4.clone());
    let at = pad(&occ4, "1")["at"].clone();
    let (px, py) = (at[0].as_i64().unwrap() + 500_000, at[1].as_i64().unwrap());
    let mut worst = Duration::ZERO;
    let mut each = Vec::new();
    for i in 0..5 {
        let t = Instant::now();
        ryueda(&[
            "board",
            "place",
            "main",
            &refdes,
            "--at",
            &format!("{},{}", mm(px), mm(py + (i % 2) * 50_000)),
        ]);
        let took = t.elapsed();
        worst = worst.max(took);
        each.push(took);
    }
    println!(
        "scale board: a part on the in1 plane's net moved: worst {worst:?}, median {:?}, rounds {each:?}",
        judged(&each, false)
    );
    // The worst of five with RYUEDA_BARS=1, met since ryueda 21.D (#1112);
    // loose, the median, printed only: the in1 plane's refill follows the
    // runner's cores (#1200).
    held_over(
        &each,
        Duration::from_millis(250),
        "#1126 to #1130, #1112, #1200",
    );
    // A route with its delta (design 1036, ryueda 8.B): one generated
    // track deleted and its connection routed in shove mode, within 7.E's
    // accepted write time plus 100 ms.
    let mut names: Vec<_> = std::fs::read_dir(board.join("boards/main/tracks"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| !p.file_name().unwrap().to_string_lossy().starts_with('x'))
        .collect();
    names.sort();
    // The first track from the middle on whose deletion opens its net
    // (some nets are joined by a plane as well).
    let mut tnet = String::new();
    for gone in names[names.len() / 2..].iter().take(40) {
        let t: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(gone).unwrap()).unwrap();
        let net = t["net"].as_str().unwrap().to_owned();
        let tid = gone.file_stem().unwrap().to_string_lossy().into_owned();
        ryueda(&["board", "track", "delete", "main", &tid]);
        let open = ryueda(&["board", "ratsnest", "main", "--net", &net]);
        if open["connections"]
            .as_array()
            .is_some_and(|c| !c.is_empty())
        {
            tnet = net;
            break;
        }
        ryueda(&["undo"]);
        ryueda(&["board", "status", "main"]);
    }
    assert!(!tnet.is_empty(), "a deleted track opens its net");
    let conn = format!("ratsnest:{tnet}:0");
    let mut each = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        ryueda(&[
            "board",
            "route",
            "main",
            "--net",
            &tnet,
            "--connection",
            &conn,
        ]);
        each.push(t.elapsed());
        ryueda(&["undo"]);
        // The daemon takes an undo's files in on the next request.
        ryueda(&["board", "status", "main"]);
    }
    println!(
        "scale board: a route with its delta: worst {:?}, median {:?}, rounds {each:?}",
        each.iter().max().unwrap(),
        judged(&each, false)
    );
    // The worst of five with RYUEDA_BARS=1, held since ryueda 21.D at
    // design 1374's decision, the write bar plus 100 ms (#1112, #1241);
    // loose, the median, printed only: the route's write refills the
    // board's pours, whose time follows the runner's cores (#1200).
    held_over(&each, Duration::from_millis(250), "#1112, #1241");
    ryueda(&["daemon", "stop"]);
}

/// Design 924's plane bar: the bars' generated board with a whole `top`
/// plane of its first chain's net round every other net's pads and
/// tracks, filled from shapes already built (the fill step alone timed)
/// in 500 ms. 7.D missed it at 11.6 s (#1067); 7.E's 1 µm bound took it
/// to 0.64 s on a quiet cox-worker-2, and its 8 mm tiles, filled in
/// parallel, under the bar. The plan said
/// `bottom`, but the board has no copper there and no vias, so a bottom
/// plane is one island its net never reaches.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_plane_fills_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    board_gen::write(&board, &board_gen::Spec::bar());
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let p = ryueda::project::Project::load(&board).unwrap();
    let b = &p.boards[&id];
    let s = ryueda::board::shapes::build(&p, b).unwrap();
    let net = s
        .tracks
        .iter()
        .min_by(|x, y| x.id.cmp(&y.id))
        .unwrap()
        .net
        .clone();
    let rules = ryueda::board::rules::of(&p, b).unwrap();
    let file = b.board.item.as_ref().unwrap();
    let preset = ryueda::board::preset::resolve(&p, &file.preset).unwrap();
    let pours = vec![(
        ryueda::id::Id::parse("gnd", "pour").unwrap(),
        ryueda::board::pour::Pour::whole(&net, ryueda::board::file::CopperLayer::Top),
    )];
    let t = Instant::now();
    let f = ryueda::board::pour::fill_all(&pours, &s, &rules, &preset, &[]);
    let took = t.elapsed();
    println!(
        "a top plane among {} pads and {} tracks: {} regions, {} thermals, filled in {took:?}",
        s.pads.len(),
        s.tracks.len(),
        f[0].regions.len(),
        f[0].thermals.len()
    );
    assert!(!f[0].regions.is_empty());
    // Strict: design 924's 500 ms. Loose (#1429): macos-latest's shared
    // runners took 3.85, 4.96, 5.17 and 7.36 s against ten times that
    // (release 12.B's dry run 48746208082), so 15 s, twice the worst seen.
    in_time!(
        took < bar_or(Duration::from_millis(500), Duration::from_secs(15)),
        "{took:?}"
    );
}

/// Design 732's bar: a track write on the breakout as agent round 5.D
/// routed it, through a warm daemon, with its DRC delta, in 50 ms.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_breakout_track_write_answers_its_delta_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in breakout::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in breakout::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = breakout_board::BOARD;
    let net = ryueda(&["board", "show", id, "--pads"])["pads"][0]["net"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut worst = Duration::ZERO;
    // Each timed track lies off the board, an error DRC reports, so it
    // says --allow-errors (#1565).
    for i in 0..5 {
        let y = format!("{}", 1 + i);
        let t = Instant::now();
        let v = ryueda(&[
            "board",
            "track",
            "add",
            id,
            "--net",
            &net,
            "--layer",
            "bottom",
            "--path",
            &format!("22,{y}"),
            &format!("24,{y}"),
            "--id",
            &format!("x{i}"),
            "--allow-errors",
        ]);
        worst = worst.max(t.elapsed());
        assert!(v["drc"].get("added").is_some(), "{v}");
    }
    println!("a breakout track write with its delta through a warm daemon: worst {worst:?}");
    in_time!(worst < bar(Duration::from_millis(50)), "{worst:?}");
    ryueda(&["daemon", "stop"]);
}

/// Design 924's buck bar: on the buck as agent round 7.G laid it out,
/// through a warm daemon, a write answers its DRC delta in 50 ms: a track
/// on the top pours' layer (its pours refilled), a via down to the `in1`
/// plane (the plane refilled round it), a part moved, and an undo. A
/// class rule changed, and the first write after undoing it, refill every
/// pour (about 75 ms of fills on cox-worker-2, five pours in turn): those
/// are timed and printed, not asserted, a miss accepted by the owner,
/// 2026-11-29, with #1189 to refill independent pours in parallel. The
/// times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_buck_write_answers_its_delta_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = buck_board::BOARD;
    // The bar's own GND track and via go in the bottom left corner, open
    // top GND pour over the in1 plane in the round's board (32 x 16 mm,
    // TP3 above it): DRC judges them wherever they land, so each delta is
    // real either way, so the writes say --allow-errors (#1565).
    let (x0, y0) = (3.0, 1.2);
    let outer = "top";
    let mut worst = BTreeMap::new();
    let mut time = |what: &str, args: &[&str]| {
        let t = Instant::now();
        let v = ryueda(args);
        let e = t.elapsed();
        let w = worst.entry(what.to_owned()).or_insert(Duration::ZERO);
        *w = (*w).max(e);
        println!("  {what}: {e:?}");
        // Undo answers what it put back; every other write its delta.
        assert!(what == "undo" || v.get("drc").is_some(), "{what}: {v}");
    };
    for i in 0..5 {
        let (x, y) = (x0 + 1.0 + i as f64 * 0.5, y0 + 1.0);
        let track = format!("bt{i}");
        time(
            "track on the pours' layer",
            &[
                "board",
                "track",
                "add",
                id,
                "--net",
                "rail:gnd",
                "--layer",
                outer,
                "--path",
                &format!("{x},{y}"),
                &format!("{x},{}", y + 0.4),
                "--id",
                &track,
                "--allow-errors",
            ],
        );
        time(
            "via to the plane",
            &[
                "board",
                "via",
                "add",
                id,
                "--net",
                "rail:gnd",
                "--at",
                &format!("{x},{}", y + 0.4),
                "--id",
                &format!("bv{i}"),
                "--allow-errors",
            ],
        );
        time(
            "part moved",
            &[
                "board",
                "place",
                id,
                "TP3",
                "--at",
                &format!("{},{}", x + 0.1, y + 2.0),
                // 16.B: TP3's designator lands on J5/2 here (silk_over_pad).
                "--allow-errors",
            ],
        );
        time("undo", &["undo"]);
    }
    // Asserted since ryueda 8.B (#1189): pours fill in waves, and the
    // state before a rebuild is kept for its undo.
    // An undo reads the project again but leaves the board's check and
    // fills to the next request that asks for them (#2303). So a rule
    // change is timed both ways: straight after an undo, with that fill,
    // and once a read has settled the undo (#1853).
    for i in 0..3 {
        let x = x0 + 4.0 + i as f64 * 0.5;
        let clearance = format!("clearance=0.{}mm", 25 + i);
        let at = format!("{},{}", x0 + 1.1 + i as f64 * 0.5, y0 + 3.0);
        ryueda(&["board", "place", id, "TP3", "--at", &at, "--allow-errors"]);
        ryueda(&["undo"]);
        time(
            "rule changed straight after an undo",
            &["board", "rules", "set", id, "--class", "power", &clearance],
        );
        ryueda(&["undo"]);
        ryueda(&["board", "status", id]);
        time(
            "rule changed",
            &["board", "rules", "set", id, "--class", "power", &clearance],
        );
        time("undo", &["undo"]);
        // The next request that asks brings the board's check up to the
        // undo: a read settles it, so the timed write starts warm.
        ryueda(&["board", "status", id]);
        time(
            "first write after its undo",
            &[
                "board",
                "track",
                "add",
                id,
                "--net",
                "rail:gnd",
                "--layer",
                outer,
                "--path",
                &format!("{x},{y0}"),
                &format!("{x},{}", y0 + 0.4),
                "--id",
                &format!("ba{i}"),
                "--allow-errors",
            ],
        );
    }
    println!("buck writes with their deltas through a warm daemon, worst: {worst:#?}");
    for (what, w) in &worst {
        in_time!(*w < bar(Duration::from_millis(50)), "{what}: {w:?}");
    }
    ryueda(&["daemon", "stop"]);
}

/// One JSON-RPC connection to the daemon `warm` started in `run` (its
/// only socket), as ryueda-app's window holds one: a scene's `have` of
/// tens of thousands of hashes is too long for a command line.
#[cfg(unix)]
struct Rpc {
    reader: std::io::BufReader<std::os::unix::net::UnixStream>,
    writer: std::os::unix::net::UnixStream,
    next: u64,
}

#[cfg(unix)]
impl Rpc {
    fn open(run: &Path) -> Rpc {
        let sock = std::fs::read_dir(run)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "sock"))
            .expect("the daemon's socket");
        let writer = std::os::unix::net::UnixStream::connect(sock).unwrap();
        let reader = std::io::BufReader::new(writer.try_clone().unwrap());
        let mut rpc = Rpc {
            reader,
            writer,
            next: 1,
        };
        rpc.request("session.hello", serde_json::json!({"kind": "agent"}));
        rpc
    }

    /// `method` with `params`, its result; it must succeed.
    fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.request_bytes(method, params).0
    }

    /// [`Rpc::request`], with the bytes a bytes answer carries after its
    /// line.
    fn request_bytes(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> (serde_json::Value, Vec<u8>) {
        use std::io::{BufRead, Read, Write};
        let id = self.next;
        self.next += 1;
        let line =
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.writer, "{line}").unwrap();
        self.writer.flush().unwrap();
        loop {
            let mut got = String::new();
            assert!(
                self.reader.read_line(&mut got).unwrap() > 0,
                "the daemon hung up"
            );
            let v: serde_json::Value = serde_json::from_str(&got).unwrap();
            if v["id"] == id {
                assert!(v.get("error").is_none(), "{method}: {v}");
                let mut bytes =
                    vec![0; v["result"]["binary"]["length"].as_u64().unwrap_or(0) as usize];
                self.reader.read_exact(&mut bytes).unwrap();
                return (v["result"].clone(), bytes);
            }
        }
    }
}

/// Design 1035's scene bar (ryueda 14.A): the buck's board scene, every
/// layer, through a warm daemon in 50 ms, worst of five after a first,
/// its planes as the window asks them (bytes, the owner's choice (a)).
/// The times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_bucks_scene_through_a_warm_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let scene = [
        "board",
        "scene",
        "buck",
        "--planes",
        "binary",
        "--out",
        "planes.bin",
    ];
    let first = ryueda(&scene);
    let owners = first["owners"].as_array().unwrap().len();
    let mut rounds = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let v = ryueda(&scene);
        rounds.push(t.elapsed());
        assert_eq!(v["owners"].as_array().unwrap().len(), owners);
    }
    println!(
        "the buck's scene ({owners} owners) through a warm daemon: worst {:?}, rounds {rounds:?}",
        rounds.iter().max().unwrap()
    );
    ryueda(&["daemon", "stop"]);
    // The worst round with RYUEDA_BARS=1, else the median (#1406: one
    // stalled round on a shared runner, 759.6 ms on windows-latest, where
    // a quiet Linux box takes 4.7 ms).
    let judged = judged(&rounds, strict());
    in_time!(judged <= bar(Duration::from_millis(50)), "{rounds:?}");
}

/// Design 1035's scale bars (ryueda 14.A) on `Spec::scale()`, through a
/// warm daemon that has checked the board: its scene from nothing
/// flattened in 2 s, and after a top track write (as 7.E's bar writes
/// one), the scene again since the token the window held in 150 ms. The
/// scenes go over one connection, as the window's do, their planes as
/// bytes (the owner's choice (a), 2026-11-30).
#[test]
#[cfg(unix)]
#[ignore = "release, a quiet machine: cargo test -p ryueda --release --test bar -- --ignored"]
fn the_scale_boards_scene_cold_and_after_a_write() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec::scale();
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["board", "drc", "main"]);
    let mut rpc = Rpc::open(&run);
    let t = Instant::now();
    let (sc, planes) =
        rpc.request_bytes("board.scene", json!({"board": "main", "planes": "binary"}));
    let cold = t.elapsed();
    let owners = sc["owners"].as_array().unwrap().len();
    let token = sc["token"].as_str().unwrap().to_owned();
    let pads = ryueda(&["board", "show", "main", "--pads"])["pads"].clone();
    let p1 = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["occurrence"] == spec.occurrence(1).as_str() && x["number"] == "2")
        .cloned()
        .unwrap();
    let net = p1["net"].as_str().unwrap().to_owned();
    let (x, y) = (p1["at"][0].as_i64().unwrap(), p1["at"][1].as_i64().unwrap());
    let mm = |v: i64| format!("{}", v as f64 / 1e6);
    ryueda(&[
        "board",
        "track",
        "add",
        "main",
        "--net",
        &net,
        "--layer",
        "top",
        "--path",
        &format!("{},{}", mm(x), mm(y + 100_000)),
        &format!("{},{}", mm(x + 300_000), mm(y + 100_000)),
        "--id",
        "x0",
    ]);
    let t = Instant::now();
    let (again, _) = rpc.request_bytes(
        "board.scene",
        json!({"board": "main", "planes": "binary", "since": token}),
    );
    let after = t.elapsed();
    assert_eq!(again["since"], token.as_str(), "a delta, not whole");
    let sent = again["owners"].as_array().unwrap().len();
    println!(
        "scale board's scene: {owners} owners, {} bytes of JSON and {} of planes, from nothing in {cold:?}; after a top track write, {sent} owners sent again in {after:?}",
        sc.to_string().len(),
        planes.len()
    );
    assert!(sent > 0 && sent < owners / 10, "{sent} of {owners}");
    drop(rpc);
    ryueda(&["daemon", "stop"]);
    in_time!(cold <= bar(Duration::from_secs(2)), "{cold:?}");
    in_time!(after <= bar(Duration::from_millis(150)), "{after:?}");
}

/// Design 1361's query bars (ryueda 19.C) on `Spec::scale()`'s board
/// through a warm daemon: `kind=via net=<the in2 plane's net>` in 100 ms
/// and `within=0.25mm:(kind=smd_pad)` in 500 ms, best of three after one
/// untimed (the board's check and owners kept).
#[test]
#[cfg(unix)]
#[ignore = "release, a quiet machine: cargo test -p ryueda --release --test bar -- --ignored"]
fn the_scale_boards_queries() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec::scale();
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["board", "drc", "main"]);
    // Connection 0's net: the in2 plane's, through vias.
    let pads = ryueda(&["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["occurrence"] == spec.occurrence(0).as_str() && x["number"] == "2")
        .and_then(|x| x["net"].as_str())
        .unwrap()
        .to_owned();
    let mut rpc = Rpc::open(&run);
    for (text, want) in [
        (format!("kind=via net={net}"), Duration::from_millis(100)),
        (
            "within=0.25mm:(kind=smd_pad)".to_owned(),
            Duration::from_millis(500),
        ),
    ] {
        let ask = json!({"query": text, "board": "main"});
        let first = rpc.request("query", ask.clone());
        assert!(first["count"].as_u64().unwrap() > 0, "{text}: {first}");
        let mut rounds = Vec::new();
        for _ in 0..3 {
            let t = Instant::now();
            let v = rpc.request("query", ask.clone());
            rounds.push(t.elapsed());
            assert_eq!(v["count"], first["count"]);
        }
        let best = *rounds.iter().min().unwrap();
        println!(
            "scale board: query {text:?}: {} matches, best of three {best:?} (bar {want:?})",
            first["count"]
        );
        in_time!(best <= bar(want), "{text}: {best:?}");
    }
    drop(rpc);
    ryueda(&["daemon", "stop"]);
}

/// Design 1035's bars for plan 14.B on `Spec::scale()`'s board, through
/// a warm daemon: `diff --boards --drc` between two committed revisions (a
/// top track added between them) in 3 s, best of three after one
/// untimed (the revisions' boards checked once and kept); and a compare
/// scene against HEAD since the window's token, after a working write,
/// in 250 ms (the plain scene's 150 ms and 100 ms for the compare).
#[test]
#[cfg(unix)]
#[ignore = "release, a quiet machine: cargo test -p ryueda --release --test bar -- --ignored"]
fn the_scale_boards_diff_and_compare() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec::scale();
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    git(&board, &["add", "-A"]);
    git(&board, &["commit", "-q", "-m", "scale"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["board", "drc", "main"]);
    let pads = ryueda(&["board", "show", "main", "--pads"])["pads"].clone();
    let p1 = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["occurrence"] == spec.occurrence(1).as_str() && x["number"] == "2")
        .cloned()
        .unwrap();
    let net = p1["net"].as_str().unwrap().to_owned();
    let (x, y) = (p1["at"][0].as_i64().unwrap(), p1["at"][1].as_i64().unwrap());
    let mm = |v: i64| format!("{}", v as f64 / 1e6);
    let track = |id: &str, dy: i64| {
        ryueda(&[
            "board",
            "track",
            "add",
            "main",
            "--net",
            &net,
            "--layer",
            "top",
            "--path",
            &format!("{},{}", mm(x), mm(y + dy)),
            &format!("{},{}", mm(x + 300_000), mm(y + dy)),
            "--id",
            id,
        ]);
    };
    track("x0", 100_000);
    git(&board, &["add", "-A"]);
    git(&board, &["commit", "-q", "-m", "a track"]);
    let diff = || {
        let t = Instant::now();
        let v = ryueda(&[
            "diff", "--from", "HEAD~1", "--to", "HEAD", "--boards", "--drc",
        ]);
        (t.elapsed(), v)
    };
    let (first, v) = diff();
    assert_eq!(
        v["boards"][0]["counts"]["tracks"]["added"], 1,
        "{}",
        v["boards"]
    );
    let best = (0..3).map(|_| diff().0).min().unwrap();
    // The compare scene: whole once, then since its token after a write.
    let mut rpc = Rpc::open(&run);
    let ask = |since: Option<&str>| {
        let mut p = json!({"board": "main", "planes": "binary", "compare": "HEAD"});
        if let Some(t) = since {
            p["since"] = json!(t);
        }
        p
    };
    let (sc, _) = rpc.request_bytes("board.scene", ask(None));
    let token = sc["token"].as_str().unwrap().to_owned();
    track("x1", 200_000);
    let (sc, _) = rpc.request_bytes("board.scene", ask(Some(&token)));
    let token = sc["token"].as_str().unwrap().to_owned();
    track("x2", 300_000);
    let t = Instant::now();
    let (again, _) = rpc.request_bytes("board.scene", ask(Some(&token)));
    let compare = t.elapsed();
    assert_eq!(again["since"], token.as_str(), "a delta, not whole");
    assert_eq!(
        again["marks"]["main:track/x2"], "added",
        "{}",
        again["marks"]
    );
    println!(
        "scale board: diff --boards --drc between two revisions first {first:?}, best of three after {best:?}; a compare scene after a write {compare:?} ({} marks)",
        again["marks"].as_object().unwrap().len()
    );
    drop(rpc);
    ryueda(&["daemon", "stop"]);
    in_time!(best <= bar(Duration::from_secs(3)), "{best:?}");
    in_time!(compare <= bar(Duration::from_millis(250)), "{compare:?}");
}

/// Design 1036's bars (ryueda 8.A) on the buck through a warm daemon: a
/// `board route` of one leg (R8/2 to R7/1, its track deleted) in
/// walkaround, with its DRC delta, in 50 ms; and a dry run of a track
/// write within 1.2 times the real write by their medians of five (or within 3 ms). The times
/// include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_buck_route_and_a_dry_run_are_within_their_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = buck_board::BOARD;
    ryueda(&["board", "track", "delete", id, "m4nmut3ikf"]);
    ryueda(&["board", "status", id]);
    let mut route = Duration::ZERO;
    for _ in 0..5 {
        let t = Instant::now();
        let v = ryueda(&[
            "board",
            "route",
            id,
            "--net",
            "n_r7_1",
            "--connection",
            "ratsnest:n_r7_1:0",
            "--mode",
            "walkaround",
        ]);
        let e = t.elapsed();
        route = route.max(e);
        println!("  route: {e:?}");
        assert!(v["drc"].get("added").is_some(), "{v}");
        ryueda(&["undo"]);
        // The daemon takes an undo's files in on the next request: a
        // read settles it, so each timed request starts warm.
        ryueda(&["board", "status", id]);
    }
    let (mut reals, mut drys) = (Vec::new(), Vec::new());
    for i in 0..5 {
        let x = 4.0 + i as f64 * 0.5;
        let path = [format!("{x},2.2"), format!("{x},2.6")];
        let add = |extra: Option<&str>| {
            let mut args = vec![
                "board", "track", "add", id, "--net", "rail:gnd", "--layer", "top", "--path",
                &path[0], &path[1], "--id", "dz",
            ];
            args.extend(extra);
            let t = Instant::now();
            let v = ryueda(&args);
            (t.elapsed(), v)
        };
        let (d, v) = add(Some("--dry-run"));
        assert_eq!(v["dry_run"], true, "{v}");
        drys.push(d);
        let (e, _) = add(None);
        reals.push(e);
        ryueda(&["undo"]);
        // The daemon takes an undo's files in on the next request: a
        // read settles it, so each timed request starts warm.
        ryueda(&["board", "status", id]);
        println!("  dry {d:?}, real {e:?}");
    }
    // Design 1036's shove bar (ryueda 8.B): another net's track (`bs`,
    // net ss) laid 1.4 mm below R8/R7, and the connection routed down
    // and across 0.2 mm above it, which pushes `bs` aside, with its
    // delta, in 50 ms.
    ryueda(&[
        "board", "track", "add", id, "--net", "ss", "--layer", "top", "--path", "18,3.4", "24,3.4",
        "--id", "bs",
    ]);
    ryueda(&["board", "status", id]);
    let mut shove = Duration::ZERO;
    for _ in 0..5 {
        let t = Instant::now();
        let v = ryueda(&[
            "board",
            "route",
            id,
            "--net",
            "n_r7_1",
            "--from",
            "R8/2",
            "--to",
            "R7/1",
            "--layer",
            "top",
            "--through",
            "20.225,3.6",
            "--through",
            "21.575,3.6",
        ]);
        let e = t.elapsed();
        shove = shove.max(e);
        let n = v["shoved"].as_array().map_or(0, Vec::len);
        assert!((1..=8).contains(&n), "a shove of 1 to 8 items: {v}");
        println!("  route with a shove of {n}: {e:?}");
        ryueda(&["undo"]);
        ryueda(&["board", "status", id]);
    }
    // A drag and a via move, timed (design 1036 sets them no bar).
    let mut drag = Duration::ZERO;
    let mut moved = Duration::ZERO;
    for _ in 0..5 {
        let t = Instant::now();
        ryueda(&["board", "track", "drag", id, "bs", "--by", "0,-0.2"]);
        drag = drag.max(t.elapsed());
        ryueda(&["undo"]);
        ryueda(&["board", "status", id]);
        let t = Instant::now();
        ryueda(&["board", "via", "move", id, "2gpn6wvatz", "--to", "4.3,2.5"]);
        moved = moved.max(t.elapsed());
        ryueda(&["undo"]);
        ryueda(&["board", "status", id]);
    }
    println!(
        "buck route through a warm daemon, worst {route:?}; with a shove {shove:?}; a drag {drag:?}, a via move {moved:?}"
    );
    in_time!(shove < bar(Duration::from_millis(50)), "{shove:?}");
    in_time!(route < bar(Duration::from_millis(50)), "{route:?}");
    // The dry run against the write, by their medians (ryueda 8.B): at
    // about 15 ms one slow run in five moved the worst-of-five ratio past
    // 1.2 while the two take the same work. A difference under 3 ms (the
    // CLI's start varies by that much) passes whatever the ratio.
    let ratio = if std::env::var("RYUEDA_BARS").is_ok_and(|v| v == "1") {
        1.2
    } else {
        12.0
    };
    let median = |v: &mut Vec<Duration>| {
        v.sort();
        v[v.len() / 2]
    };
    let (dry_m, real_m) = (median(&mut drys), median(&mut reals));
    println!("track write median {real_m:?}, its dry run's {dry_m:?}");
    in_time!(
        dry_m.as_secs_f64() <= real_m.as_secs_f64() * ratio
            || dry_m.saturating_sub(real_m) < Duration::from_millis(3),
        "dry {dry_m:?} against real {real_m:?}"
    );
    ryueda(&["daemon", "stop"]);
}

/// Design 1036's RP2040 bars, through a warm daemon on the board agent
/// round 8.D routed: the USB pair (R5 and R6 to the RP2040) routed again
/// with `board pair` as the round routed it, with its delta, in 75 ms;
/// the round's last route with a via routed again, with its delta, in
/// 50 ms (recorded, not asserted: #1277); and a dry run of each within 1.2 times its write by their
/// medians of five (or within 3 ms, the owner's 8.B rule). Each round's
/// tracks and vias are deleted first, and each timed write undone and
/// settled by a read. The times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_rp2040s_pair_and_route_are_within_their_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in rp2040_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let script = rp2040_board::script();
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(script.iter().cloned())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = rp2040_board::BOARD;
    // The fixture's own calls: the last pair past R5 and R6, and the last
    // route with a via (a round tries an ID again after deleting what it
    // wrote: the last call is what stayed). Their pinned --id names what
    // they wrote.
    let call = |pred: &dyn Fn(&Vec<String>) -> bool| {
        script
            .iter()
            .rev()
            .find(|c| pred(c))
            .cloned()
            .expect("the round's call")
    };
    let pair = call(&|c| c[1] == "pair" && c.iter().any(|a| a == "n_r5_2" || a == "n_r6_2"));
    let route =
        call(&|c| c[1] == "route" && c.iter().any(|a| a == "--via" || a.contains("\"via\"")));
    let prefix = |c: &Vec<String>| {
        let i = c.iter().position(|a| a == "--id").expect("a pinned --id");
        c[i + 1].clone()
    };
    // Every round measured first and printed, then judged: a miss never
    // hides its neighbours' numbers.
    let mut got = Vec::new();
    for (what, c, want) in [("pair", &pair, 75), ("route", &route, 50)] {
        let p = prefix(c);
        let clear = || {
            for e in std::fs::read_dir(board.join(format!("boards/{id}/tracks")))
                .unwrap()
                .flatten()
            {
                let n = e
                    .file_name()
                    .to_string_lossy()
                    .trim_end_matches(".json")
                    .to_owned();
                if n.starts_with(&format!("{p}-")) {
                    ryueda(&["board", "track", "delete", id, &n]);
                }
            }
            for e in std::fs::read_dir(board.join(format!("boards/{id}/vias")))
                .unwrap()
                .flatten()
            {
                let n = e
                    .file_name()
                    .to_string_lossy()
                    .trim_end_matches(".json")
                    .to_owned();
                if n.starts_with(&format!("{p}-")) {
                    ryueda(&["board", "via", "delete", id, &n]);
                }
            }
            ryueda(&["board", "status", id]);
        };
        clear();
        let args: Vec<&str> = c.iter().map(String::as_str).collect();
        let (mut reals, mut drys) = (Vec::new(), Vec::new());
        for _ in 0..5 {
            let mut dry = args.clone();
            dry.push("--dry-run");
            let t = Instant::now();
            let v = ryueda(&dry);
            drys.push(t.elapsed());
            assert_eq!(v["dry_run"], true, "{v}");
            ryueda(&["board", "status", id]);
            let t = Instant::now();
            let v = ryueda(&args);
            reals.push(t.elapsed());
            assert!(v["drc"].get("added").is_some(), "{v}");
            ryueda(&["undo"]);
            ryueda(&["board", "status", id]);
        }
        // The deleted calls' copper back for the next.
        ryueda(&args);
        got.push((what, want, reals, drys));
    }
    println!("RP2040 bars through a warm daemon:");
    for (what, _, reals, drys) in &got {
        println!(
            "  {what}: worst {:?}, reals {reals:?}, drys {drys:?}",
            reals.iter().max().unwrap()
        );
    }
    for (what, want, reals, drys) in &got {
        let want = Duration::from_millis(*want);
        if *what == "route" {
            // A route with a via through both planes, met since ryueda
            // 21.D took a via's holes in after its pads (#1277): the
            // worst round with RYUEDA_BARS=1, else the median, printed.
            held_over(reals, want, "#1277");
        } else {
            // The worst round with RYUEDA_BARS=1, else the median (#1406:
            // one stalled `pair` round of 1.62 s on windows-latest among
            // four of 80 to 254 ms).
            let got = judged(reals, strict());
            in_time!(got < bar(want), "{what}: {got:?} of {reals:?}");
        }
        let (r, d) = (judged(reals, false), judged(drys, false));
        in_time!(
            d.as_secs_f64() <= r.as_secs_f64() * 1.2 || d <= r + Duration::from_millis(3),
            "{what} dry run {d:?} against {r:?}"
        );
    }
    ryueda(&["daemon", "stop"]);
}

/// Design 1036's pair bar (ryueda 8.C): on the buck, BOOT and PH paired
/// at 90 Ω (the only two buck nets that meet at two parts, C7 and U1),
/// PH out of the `power` class (its 1 mm width would make the pair 1 mm
/// wide), BOOT's track deleted: `board pair` from C7 to U1 with its delta
/// through a warm daemon, in 75 ms, worst of five.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_buck_pair_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = buck_board::BOARD;
    ryueda(&[
        "net",
        "edit",
        "buck/boot",
        "--pair-with",
        "ph",
        "--polarity",
        "p",
        "--impedance",
        "90 Ohm",
    ]);
    ryueda(&[
        "net",
        "edit",
        "buck/ph",
        "--impedance",
        "90 Ohm",
        "--class",
        "",
    ]);
    ryueda(&["board", "track", "delete", id, "bjp6knfuuh"]);
    ryueda(&["board", "status", id]);
    let mut worst = Duration::ZERO;
    for _ in 0..5 {
        let t = Instant::now();
        let v = ryueda(&[
            "board",
            "pair",
            id,
            "boot",
            "--from",
            "C7",
            "--to",
            "U1",
            "--through",
            "14,11.7",
            "--through",
            "14,11.1",
        ]);
        let e = t.elapsed();
        worst = worst.max(e);
        println!("  pair: {e:?}");
        assert!(v["drc"].get("added").is_some(), "{v}");
        assert_eq!(v["tracks"].as_array().map(Vec::len), Some(2), "{v}");
        ryueda(&["undo"]);
        // The daemon takes an undo's files in on the next request.
        ryueda(&["board", "status", id]);
    }
    println!("buck pair through a warm daemon, worst {worst:?}");
    in_time!(worst < bar(Duration::from_millis(75)), "{worst:?}");
    ryueda(&["daemon", "stop"]);
}

/// Design 1358's query bars (ryueda 17.A, plan 1369, question 1917) on
/// the buck through a warm daemon, worst of five: `board near` 20 ms,
/// `board describe` 150 ms, `board swap` with its delta 150 ms.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_bucks_queries_and_swap_are_within_their_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = buck_board::BOARD;
    ryueda(&["board", "status", id]);
    let time = |args: &[&str], undo: bool| -> Duration {
        let mut worst = Duration::ZERO;
        for _ in 0..5 {
            let t = Instant::now();
            ryueda(args);
            let e = t.elapsed();
            println!("  {}: {e:?}", args[1]);
            worst = worst.max(e);
            if undo {
                ryueda(&["undo"]);
                // The daemon takes an undo's files in on the next request.
                ryueda(&["board", "status", id]);
            }
        }
        worst
    };
    let near = time(&["board", "near", id, "C4/2", "--within", "1mm"], false);
    let describe = time(&["board", "describe", id], false);
    // 15.A: swapped to a footprint whose courtyard touches R22's (drc_courtyard_overlap)
    let swap = time(
        &[
            "board",
            "swap",
            id,
            "C4",
            "--of",
            "c_4_7uf",
            "--allow-errors",
        ],
        true,
    );
    println!("buck near {near:?}, describe {describe:?}, swap {swap:?}, worst of five");
    in_time!(near < bar(Duration::from_millis(20)), "{near:?}");
    in_time!(describe < bar(Duration::from_millis(150)), "{describe:?}");
    in_time!(swap < bar(Duration::from_millis(150)), "{swap:?}");
    ryueda(&["daemon", "stop"]);
}

/// Design 1358's describe on the RP2040 (ryueda 17.A, question 1917),
/// round 8.D's board through a warm daemon, worst of five, recorded
/// against 250 ms rather than asserted.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_rp2040s_describe_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in rp2040_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(rp2040_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = rp2040_board::BOARD;
    ryueda(&["board", "status", id]);
    let mut worst = Duration::ZERO;
    for _ in 0..5 {
        let t = Instant::now();
        let v = ryueda(&["board", "describe", id]);
        let e = t.elapsed();
        println!("  describe: {e:?}");
        worst = worst.max(e);
        assert_eq!(v["parts"].as_array().map(Vec::len), Some(53), "{v}");
    }
    println!("rp2040 describe through a warm daemon, worst {worst:?}");
    recorded(
        worst,
        Duration::from_millis(250),
        "design 1358, question 1917",
    );
    ryueda(&["daemon", "stop"]);
}

/// Design 1358's fanout bar (ryueda 17.C): `board fanout` of the
/// RP2040's QFN-56 (U3's ten plane pads, each to its plane) through a
/// warm daemon on the board placed with its planes and no copper, worst
/// of five dry runs: 1 s.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_rp2040s_fanout_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in rp2040_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(rp2040_board::placed())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = rp2040_board::BOARD;
    ryueda(&["board", "status", id]);
    let mut worst = Duration::ZERO;
    for _ in 0..5 {
        let t = Instant::now();
        let v = ryueda(&["--dry-run", "board", "fanout", id, "U3"]);
        let e = t.elapsed();
        println!("  fanout: {e:?}");
        worst = worst.max(e);
        assert_eq!(v["fanned"].as_array().map(Vec::len), Some(10), "{v}");
    }
    println!("rp2040 fanout of U3 through a warm daemon, worst {worst:?}");
    in_time!(worst < bar(Duration::from_millis(1000)), "{worst:?}");
    ryueda(&["daemon", "stop"]);
}

/// Design 1358's search and site bars (ryueda 17.B, question 1934) on
/// the buck through a warm daemon, worst of five, nothing written:
/// buck_en's opened connection routed by the search (a dry run) 250 ms,
/// its three candidates 600 ms, a via site with its stub 150 ms, a
/// designator's sites 150 ms, a part's sites 1 s.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_bucks_search_and_sites_are_within_their_bars() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = buck_board::BOARD;
    ryueda(&["board", "unroute", id, "--net", "buck_en"]);
    ryueda(&["board", "status", id]);
    let time = |args: &[&str]| -> Duration {
        let mut worst = Duration::ZERO;
        for _ in 0..5 {
            let t = Instant::now();
            ryueda(args);
            let e = t.elapsed();
            println!("  {}: {e:?}", args.join(" "));
            worst = worst.max(e);
        }
        worst
    };
    let conn = "ratsnest:buck_en:0";
    let search = time(&[
        "--dry-run",
        "board",
        "route",
        id,
        "--net",
        "buck_en",
        "--connection",
        conn,
        "--mode",
        "walkaround",
    ]);
    let cands = time(&[
        "board",
        "route",
        id,
        "--net",
        "buck_en",
        "--connection",
        conn,
        "--candidates",
        "3",
    ]);
    // The via site is asked for TP3/1 (ryueda 16.D): the buck's repair
    // (16.D's Task 22, the coxswain's ruling 2) put a filled via in C4's
    // own ground pad, so C4/1's search starts beside a via and judges
    // about twice the candidates. TP3/1's search on main is C4/1's old
    // one (113 ms each, worst of five, cox-worker-2); C4/1 is still
    // timed and printed, not judged, so the in-pad vias' cost stays seen.
    let via = time(&[
        "board",
        "find-site",
        id,
        "--via",
        "--net",
        "rail:gnd",
        "--for",
        "TP3/1",
    ]);
    let via_in_pad = time(&[
        "board",
        "find-site",
        id,
        "--via",
        "--net",
        "rail:gnd",
        "--for",
        "C4/1",
    ]);
    let des = time(&["board", "find-site", id, "--designator", "C4"]);
    let part = time(&["board", "find-site", id, "--part", "C4", "--near", "U1"]);
    // A place compared by lint (ryueda 16.I): `nearest` is what 16.H did,
    // so its time is the yardstick; recorded, for the plan's 1.5 times.
    let place = |prefer: &str| {
        time(&[
            "--dry-run",
            "--allow-errors",
            "board",
            "place",
            id,
            "C8",
            "--near",
            "U1",
            "--within",
            "20mm",
            "--prefer",
            prefer,
        ])
    };
    let [near, tied, lint] = ["nearest", "tied", "lint"].map(place);
    println!(
        "buck place, worst of five: nearest {near:?}, tied {tied:?} ({:.2} times), lint {lint:?} ({:.2} times)",
        tied.as_secs_f64() / near.as_secs_f64(),
        lint.as_secs_f64() / near.as_secs_f64()
    );
    println!(
        "buck search {search:?}, candidates {cands:?}, via site {via:?} (C4/1 beside its in-pad via, recorded: {via_in_pad:?}), designator {des:?}, part {part:?}, worst of five"
    );
    in_time!(search < bar(Duration::from_millis(250)), "{search:?}");
    in_time!(cands < bar(Duration::from_millis(600)), "{cands:?}");
    in_time!(via < bar(Duration::from_millis(150)), "{via:?}");
    in_time!(des < bar(Duration::from_millis(150)), "{des:?}");
    in_time!(part < bar(Duration::from_millis(1000)), "{part:?}");
    ryueda(&["daemon", "stop"]);
}

/// Design 1358's RP2040 search (ryueda 17.B): round 8.D's last route
/// with a via, its copper deleted, routed again with its steps left out
/// (the search finds the layers), a dry run through a warm daemon,
/// worst of five, recorded against 250 ms.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_rp2040s_search_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in rp2040_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let script = rp2040_board::script();
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(script.iter().cloned())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = rp2040_board::BOARD;
    let c = script
        .iter()
        .rev()
        .find(|c| c[1] == "route" && c.iter().any(|a| a == "--via" || a.contains("\"via\"")))
        .cloned()
        .expect("the round's route with a via");
    let i = c.iter().position(|a| a == "--id").expect("a pinned --id");
    let prefix = c[i + 1].clone();
    for folder in ["tracks", "vias"] {
        for e in std::fs::read_dir(board.join(format!("boards/{id}/{folder}")))
            .unwrap()
            .flatten()
        {
            let n = e
                .file_name()
                .to_string_lossy()
                .trim_end_matches(".json")
                .to_owned();
            if n.starts_with(&format!("{prefix}-")) {
                let what = if folder == "tracks" { "track" } else { "via" };
                ryueda(&["board", what, "delete", id, &n]);
            }
        }
    }
    // The call without its steps: --through, --via and --to-layer taken
    // out (or `steps` from its ops), and no --id.
    let mut args: Vec<String> = Vec::new();
    let mut k = 0;
    while k < c.len() {
        match c[k].as_str() {
            "--through" | "--via" | "--to-layer" | "--id" => k += 2,
            "--ops" => {
                let mut v: serde_json::Value = serde_json::from_str(&c[k + 1]).unwrap();
                if let Some(o) = v.as_object_mut() {
                    o.remove("steps");
                    o.remove("id");
                }
                args.push("--ops".into());
                args.push(v.to_string());
                k += 2;
            }
            _ => {
                args.push(c[k].clone());
                k += 1;
            }
        }
    }
    args.insert(0, "--dry-run".into());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    ryueda(&["board", "status", id]);
    let mut worst = Duration::ZERO;
    let mut searched = serde_json::Value::Null;
    for _ in 0..5 {
        let t = Instant::now();
        let v = ryueda(&args);
        worst = worst.max(t.elapsed());
        searched = v["searched"].clone();
    }
    println!("rp2040 route without its steps, worst {worst:?}; searched {searched}");
    recorded(worst, Duration::from_millis(250), "design 1358");
    ryueda(&["daemon", "stop"]);
}

/// Design 1731's bar (ryueda 24.A, question 2469): round 3's N_JP6_2,
/// JP6/2 to SW2/1 across the open round-3 board (the committed
/// `rp2040-searched-open` CLI fixture), searched over top, bottom and in2
/// and routed, a dry run through a warm daemon, worst of five, under 3.5 s
/// (5.3 s to refuse it before 24.A). The design's 1 s was re-baselined by
/// the owner's choice (A) for 24.A: 2.99 to 3.10 s at 12dcfa95e, 1.97 to
/// 2.00 s at 6a9109500 on bars.yml; #2119 takes it back to 1 s.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_board_crossing_search_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/rp2040-searched-open");
    copy_dir(&fixture, dir.path());
    let board = dir.path().join("board");
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    let id = rp2040_board::BOARD;
    ryueda(&["board", "status", id]);
    let args = [
        "--dry-run",
        "board",
        "route",
        id,
        "--from",
        "JP6/2",
        "--to",
        "SW2/1@p1",
        "--search-layers",
        "top,bottom,in2",
    ];
    let mut worst = Duration::ZERO;
    let mut searched = serde_json::Value::Null;
    for _ in 0..5 {
        let t = Instant::now();
        let v = ryueda(&args);
        worst = worst.max(t.elapsed());
        assert!(v["searched"].is_object(), "the route as asked passed: {v}");
        searched = v["searched"].clone();
    }
    println!("JP6/2 to SW2/1 across the board, worst {worst:?}; searched {searched}");
    ryueda(&["daemon", "stop"]);
    // The owner's choice A (ryueda 24.A): 3.5 s until #2119 reaches 1 s.
    in_time!(worst < bar(Duration::from_millis(3_500)), "{worst:?}");
}

/// Design 1731's bar for lanes (ryueda 24.B): round 2's seven nets under
/// the RP2040's QFN as one band, `--ends free`, a dry run through a warm
/// daemon, worst of five, under 2 s. The two-net band with its entries
/// and exits is timed and printed; the design set no bar for it.
///
/// Its middle is at 16.5, not round 2's 16.08: since ryueda 16.K (#2385)
/// USB's two lanes are as wide as the board's `pair.width`, 0.3 mm, so the
/// band is 2.65 mm wide, not 2.0, and would meet C9/1 there.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_round_2_band_is_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/rp2040-round");
    copy_dir(&fixture, dir.path());
    let board = dir.path().join("board");
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    let id = rp2040_board::BOARD;
    ryueda(&["board", "status", id]);
    let free = [
        "--dry-run",
        "board",
        "lanes",
        id,
        "--net",
        "usb_dp",
        "--net",
        "usb_dm",
        "--net",
        "rail:vbus",
        "--net",
        "n_jp6_2",
        "--net",
        "run",
        "--net",
        "swdio",
        "--net",
        "swclk",
        "--through",
        "19.6,16.5",
        "--through",
        "29.3,16.5",
        "--layer",
        "bottom",
        "--ends",
        "free",
    ];
    let ends = [
        "--dry-run",
        "board",
        "lanes",
        id,
        "--net",
        "rail:vbus",
        "--from",
        "J2/A4",
        "--to",
        "J6/1",
        "--net",
        "n_jp6_2",
        "--from",
        "JP6/2",
        "--to",
        "SW2/1@p2",
        "--order",
        "given",
        "--through",
        "10.75,13.0",
        "--through",
        "10.75,15.63",
        "--through",
        "29.3,15.63",
        "--layer",
        "bottom",
    ];
    let worst = |args: &[&str], lanes: usize| {
        let mut worst = Duration::ZERO;
        for _ in 0..5 {
            let t = Instant::now();
            let v = ryueda(args);
            worst = worst.max(t.elapsed());
            assert_eq!(v["lanes"].as_array().unwrap().len(), lanes, "{v}");
        }
        worst
    };
    let (band, joined) = (worst(&free, 7), worst(&ends, 2));
    println!("lanes: round 2's seven, worst {band:?}; two with their ends, worst {joined:?}");
    ryueda(&["daemon", "stop"]);
    in_time!(band < bar(Duration::from_secs(2)), "{band:?}");
}

/// `from`'s files and folders copied into `to`.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// Design 1036's router bar (ryueda 8.A): `ryu_route::route::route` alone
/// on `Spec::bar()`'s board, routing a deleted track's connection, in
/// 20 ms, worst of five.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_router_alone_is_within_its_bar() {
    use ryu_board::geom::Point;
    use ryu_route::route::Ask;
    use ryueda::board::routecmd::{DETOUR_FACTOR, ROUTING_GRID_NM, VIA_SEARCH_NM};
    let spec = board_gen::Spec::bar();
    let dir = tempfile::tempdir().unwrap();
    board_gen::write(dir.path(), &spec);
    let tracks = dir.path().join("boards/main/tracks");
    let mut names: Vec<_> = std::fs::read_dir(&tracks)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    names.sort();
    let gone = &names[names.len() / 2];
    let t: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(gone).unwrap()).unwrap();
    std::fs::remove_file(gone).unwrap();
    let pts = t["points"].as_array().unwrap();
    let at = |v: &serde_json::Value| Point::new(v[0].as_i64().unwrap(), v[1].as_i64().unwrap());
    let (from, to) = (at(&pts[0]), at(pts.last().unwrap()));
    let layer = if t["layer"] == "top" {
        0
    } else {
        spec.layers - 1
    };
    let p = ryueda::project::Project::load(dir.path()).unwrap();
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let check = ryueda::board::drc::check(&p, &p.boards[&id]).unwrap();
    let world = ryueda::board::routeworld::RouteWorld::new(&check);
    let net = world.net_or_new(t["net"].as_str().unwrap());
    let ask = Ask {
        net,
        from,
        to,
        layer,
        steps: Vec::new(),
        corners: ryu_route::leg::Corners::Deg45,
        posture: ryu_route::leg::Posture::Straight,
        radius: 3 * spec.width,
        width: vec![spec.width; spec.layers],
        via_diameter: spec.via.1,
        grid: ROUTING_GRID_NM,
        via_search: VIA_SEARCH_NM,
        sides: Vec::new(),
        via_prefer: None,
        detour_factor: DETOUR_FACTOR,
        mode: ryu_route::route::Mode::Walkaround,
        caps: ryu_route::shove::Caps::DEFAULT,
    };
    let mut worst = Duration::ZERO;
    for _ in 0..5 {
        let t = Instant::now();
        let r = ryu_route::route::route(&ask, &world, &world);
        worst = worst.max(t.elapsed());
        assert!(r.is_ok(), "the deleted track's connection routes");
    }
    println!("the router alone on Spec::bar()'s board: worst {worst:?}");
    in_time!(worst < bar(Duration::from_millis(20)), "{worst:?}");
    // The shove alone (ryueda 8.B): the middle track's first segment
    // dragged 0.2 mm towards its neighbours, and whatever it then comes
    // too near pushed aside, in 20 ms.
    use ryu_route::world::{Movable, Obstacles};
    let world = ryueda::board::routeworld::RouteWorld::new(&check).shoving(true);
    let mid = &names[names.len() / 2 + 1];
    let tid = mid.file_stem().unwrap().to_string_lossy().into_owned();
    let key = ryueda::board::routeworld::RouteKey::Copper(ryueda::board::layout::Key::Track(tid));
    let was = world.movable(&key).expect("a generated track moves");
    let Movable::Track { pts, .. } = &was else {
        unreachable!()
    };
    let by = if pts[1].y == pts[0].y {
        (0, 200_000)
    } else {
        (200_000, 0)
    };
    let now = {
        let mut n = was.clone();
        if let Movable::Track { pts, .. } = &mut n {
            *pts = ryu_route::drag::drag(pts, 0, by).unwrap();
        }
        n
    };
    let mut worst = Duration::ZERO;
    let mut pushed = 0;
    for _ in 0..5 {
        let t = Instant::now();
        let mut trial = ryu_route::trial::Trial::new(&world);
        trial.moveto(&was, now.clone());
        let r = ryu_route::shove::shove(
            ryu_route::shove::pushers_of(&now),
            &mut trial,
            &world,
            ryu_route::shove::Caps::DEFAULT,
        );
        worst = worst.max(t.elapsed());
        pushed = trial.moved_count();
        println!("  shove: {:?}", r.as_ref().map(|_| pushed));
    }
    println!("the shove alone on Spec::bar()'s board, {pushed} moved: worst {worst:?}");
    in_time!(worst < bar(Duration::from_millis(20)), "{worst:?}");
}

/// IPC-2581 of the scale board (ryueda 9.A, design 1037): its 5,000
/// parts, four layers, planes and pours written as one file through a
/// warm daemon, worst of five within 2 s with `RYUEDA_BARS=1` (the median
/// recorded, loose). Its time is the writer's and the XML's size: the
/// check is warm.
#[test]
#[ignore = "release, a quiet machine: cargo test -p ryueda --release --test bar -- --ignored"]
fn the_scale_boards_ipc2581_through_a_warm_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec::scale();
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["board", "drc", "main"]);
    let mut each = Vec::new();
    for i in 0..5 {
        let t = Instant::now();
        let a = ryueda(&[
            "board",
            "export",
            "main",
            "--out",
            &format!("ipc{i}"),
            "--format",
            "ipc2581",
            "--time-stamp",
            "2026-01-01T00:00:00Z",
            "--allow-errors",
        ]);
        each.push(t.elapsed());
        if i == 0 {
            let bytes: u64 = a["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["bytes"].as_u64().unwrap_or(0))
                .sum();
            println!("scale board: IPC-2581 of {bytes} bytes");
        }
    }
    println!(
        "scale board: IPC-2581 through a warm daemon: worst {:?}, median {:?}, rounds {each:?}",
        each.iter().max().unwrap(),
        judged(&each, false)
    );
    recorded_over(&each, Duration::from_secs(2), "ryueda 9.A");
}

/// The scale board's PCBA document (ryueda 9.B, design 1037): its 5,000
/// parts, outline and holes written for ryucad through a warm daemon,
/// worst of five recorded over 250 ms with `RYUEDA_BARS=1` (loose
/// otherwise). The board has no models: the time is the document's.
#[test]
#[ignore = "release, a quiet machine: cargo test -p ryueda --release --test bar -- --ignored"]
fn the_scale_boards_pcba() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec::scale();
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["board", "drc", "main"]);
    let mut each = Vec::new();
    for i in 0..5 {
        let t = Instant::now();
        let a = ryueda(&["board", "mcad", "main", "--out", &format!("mcad{i}")]);
        each.push(t.elapsed());
        if i == 0 {
            println!("scale board: PCBA counts {}", a["counts"]);
        }
    }
    println!(
        "scale board: board mcad through a warm daemon: worst {:?}, median {:?}, rounds {each:?}",
        each.iter().max().unwrap(),
        judged(&each, false)
    );
    recorded_over(&each, Duration::from_millis(250), "ryueda 9.B");
}

/// Design 1035's merge bar (ryueda 14.C): the buck's board merged on two
/// branches (`buck_board::sides`: two board clashes), `merge status`
/// through a warm daemon after a hand edit of the board's name (so the
/// kept status is judged again: the merged board's check, ours' and
/// theirs', and each repair's `leaves`), best of three, within 2 s. The
/// times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_bucks_board_merge_status() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let script = |cmds: Vec<Vec<String>>| {
        for args in cmds {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&args);
        }
    };
    script(
        buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
            .collect(),
    );
    git(&board, &["add", "-A"]);
    git(&board, &["commit", "-q", "-m", "buck"]);
    let (ours, theirs) = buck_board::sides();
    git(&board, &["checkout", "-q", "-b", "theirs"]);
    script(theirs);
    git(&board, &["add", "-A"]);
    git(&board, &["commit", "-q", "-m", "theirs"]);
    git(&board, &["checkout", "-q", "main"]);
    script(ours);
    git(&board, &["add", "-A"]);
    git(&board, &["commit", "-q", "-m", "ours"]);
    // The board files merge cleanly: what they break is the status's.
    git(&board, &["merge", "--no-commit", "-q", "theirs"]);
    let first = ryueda(&["merge", "status"]);
    let clashes = |v: &serde_json::Value| {
        v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "board_clash")
            .count()
    };
    assert!(clashes(&first) >= 2, "{}", first["conflicts"]);
    let path = board.join(format!("boards/{}/board.json", buck_board::BOARD));
    let mut best = Duration::MAX;
    for round in 0..3 {
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        v["name"] = serde_json::json!(format!("buck {round}"));
        std::fs::write(&path, ryueda::canonical::to_string(&v)).unwrap();
        let t = Instant::now();
        let v = ryueda(&["merge", "status"]);
        best = best.min(t.elapsed());
        assert_eq!(clashes(&v), clashes(&first));
    }
    println!("the buck's board merge status through a warm daemon: best of three {best:?}");
    ryueda(&["daemon", "stop"]);
    in_time!(best <= bar(Duration::from_secs(2)), "{best:?}");
}

/// Design 1035's package bar (ryueda 14.E): the buck's board released,
/// then its design (its parts given maker part numbers), and each
/// packaged to a zip through a warm daemon, best of three each; their
/// sum within 5 s. The times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_bucks_packages() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let b = buck_board::BOARD;
    ryueda(&["pdm", "init"]);
    ryueda(&["props", "set", b, "number=PCB-0001"]);
    git(&board, &["add", "-A"]);
    git(&board, &["commit", "-q", "-m", "buck"]);
    ryueda(&["release", "propose", b]);
    git(&board, &["add", "-A"]);
    git(&board, &["commit", "-q", "-m", "board A"]);
    ryueda(&["props", "set", "supply", "number=PCBA-0001"]);
    let list = ryueda(&["libcomp", "list"]);
    for c in list["libcomps"].as_array().unwrap() {
        if c["mpn"].as_str().unwrap_or_default().is_empty() {
            let id = c["id"].as_str().unwrap();
            let mpn = format!("TEST-{id}");
            ryueda(&[
                "libcomp",
                "edit",
                id,
                "--manufacturer",
                "Yageo",
                "--mpn",
                &mpn,
            ]);
        }
    }
    ryueda(&["release", "propose", "supply"]);
    git(&board, &["add", "-A"]);
    git(&board, &["commit", "-q", "-m", "supply A"]);
    let mut total = Duration::ZERO;
    for part in [b, "supply"] {
        let out = dir.path().join(format!("{part}.zip"));
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let t = Instant::now();
            let v = ryueda(&["release", "package", part, "--out", out.to_str().unwrap()]);
            best = best.min(t.elapsed());
            assert_eq!(v["label"], "A", "{v}");
        }
        println!("the buck's {part} package through a warm daemon: best of three {best:?}");
        total += best;
    }
    println!("the buck's packages, board and design: {total:?}");
    ryueda(&["daemon", "stop"]);
    in_time!(total <= bar(Duration::from_secs(5)), "{total:?}");
}

/// The buck's envelope applied (ryueda 9.C, design 1037): the plate's
/// envelope (`tests/data/envelope/plate.envelope.json`, written by
/// ryucad) and a variant with one circle moved, applied alternately
/// through a warm daemon with their DRC deltas, five rounds each; the
/// worst recorded over 50 ms with `RYUEDA_BARS=1` (loose otherwise).
#[test]
#[ignore = "release, a quiet machine: cargo test -p ryueda --release --test bar -- --ignored"]
fn the_bucks_envelope_apply() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = buck_board::BOARD;
    let plate = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/envelope/plate.envelope.json");
    let mut moved = ryu_mcad::envelope::read(&std::fs::read(&plate).unwrap()).unwrap();
    moved.circles[0].at[0] += 500_000;
    let other = dir.path().join("moved.envelope.json");
    std::fs::write(&other, ryu_mcad::envelope::to_text(&moved)).unwrap();
    let (a, b) = (
        plate.to_string_lossy().into_owned(),
        other.to_string_lossy().into_owned(),
    );
    ryueda(&["board", "envelope", "apply", id, &a]);
    let mut each = Vec::new();
    for i in 0..10 {
        let file = if i % 2 == 0 { &b } else { &a };
        let t = Instant::now();
        let v = ryueda(&["board", "envelope", "apply", id, file]);
        each.push(t.elapsed());
        assert!(v.get("drc").is_some(), "{v}");
    }
    println!(
        "the buck's envelope applied through a warm daemon: worst {:?}, median {:?}, rounds {each:?}",
        each.iter().max().unwrap(),
        judged(&each, false)
    );
    recorded_over(&each, Duration::from_millis(50), "ryueda 9.C");
}

/// The Altium bars' project: 100 channels of ten resistors, 1,000 placed
/// parts with their board.
fn altium_spec(value: &'static str) -> altium_project::Spec {
    altium_project::Spec {
        channels: 100,
        parts: 10,
        scope: 2,
        board: true,
        value,
        track_mil: 10,
    }
}

/// What this machine is, for the bars' PR: its load and CPU.
fn machine() -> String {
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .unwrap_or_default()
        .lines()
        .find_map(|l| {
            l.strip_prefix("model name")
                .map(|m| m.trim_start_matches([' ', '\t', ':']).to_owned())
        })
        .unwrap_or_else(|| std::env::consts::ARCH.to_owned());
    format!(
        "{cpu}, {} threads, load {}",
        std::thread::available_parallelism().map_or(0, usize::from),
        load.split_whitespace()
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
    )
}

/// Design 1145's bar (ryueda 11.D): a generated Altium project of 1,000
/// placed parts (its PcbDoc and sheets) read and mapped to the import
/// model within 5 s, the worst of three with RYUEDA_BARS=1, else the
/// median, ten times looser; on one thread and on eight, the same model.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn an_altium_pcbdoc_of_1000_parts_reads_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let (prj, _) = altium_project::write(dir.path(), &altium_spec("1k"));
    let read = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let t = Instant::now();
            let (m, _) =
                ryueda::altium::project::read(&prj, &ryu_session::job::Job::default()).unwrap();
            (t.elapsed(), m)
        })
    };
    let mut rounds = Vec::new();
    let (_, one) = read(1);
    for _ in 0..3 {
        let (t, m) = read(8);
        assert!(m == one, "eight threads read another model than one");
        rounds.push(t);
    }
    let b = one.boards.values().next().expect("a board");
    assert_eq!(b.placements.len(), 1_000, "every part placed");
    println!(
        "a 1,000-part Altium project read and mapped: {rounds:?} ({})",
        machine()
    );
    in_time!(
        judged(&rounds, strict()) < bar(Duration::from_secs(5)),
        "{rounds:?}"
    );
}

/// Design 1145's bars held for Altium (ryueda 11.D): the same project
/// imported from nothing through a warm daemon within 10 s, and updated
/// after one value changed within 2 s: the worst of three with
/// RYUEDA_BARS=1, else the median, ten times looser.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn an_altium_project_imports_and_updates_within_its_bars() {
    let mut imports = Vec::new();
    let mut updates = Vec::new();
    for _ in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let (prj, _) = altium_project::write(&src, &altium_spec("1k"));
        let board = dir.path().join("p");
        std::fs::create_dir_all(&board).unwrap();
        let run = dir.path().join("run");
        let ryueda = warm(&board, &run, dir.path());
        ryueda(&["init"]);
        ryueda(&["info"]);
        let t = Instant::now();
        let a = ryueda(&["import", "design", prj.to_str().unwrap()]);
        imports.push(t.elapsed());
        let placed = a["written"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x.as_str().unwrap().contains("/placements/"))
            .count();
        assert_eq!(placed, 1_000, "every part placed");
        let name = a["name"].as_str().unwrap().to_owned();
        // Every resistor's value changed, the generator's one knob.
        altium_project::write(&src, &altium_spec("22k"));
        let t = Instant::now();
        let u = ryueda(&["import", "update", &name]);
        updates.push(t.elapsed());
        assert!(!u["changed"].as_array().unwrap().is_empty(), "{u}");
        ryueda(&["daemon", "stop"]);
    }
    println!(
        "a 1,000-part Altium project imported through a warm daemon: {imports:?} ({})",
        machine()
    );
    println!("updated after its values changed: {updates:?}");
    let strict = strict();
    in_time!(
        judged(&imports, strict) < bar(Duration::from_secs(10)),
        "{imports:?}"
    );
    in_time!(
        judged(&updates, strict) < bar(Duration::from_secs(2)),
        "{updates:?}"
    );
}

/// The Cadence bars' board: 1,000 seeded resistors on four layers, in
/// Allegro's shapes.
fn ipc_spec() -> ipc_gen::Spec {
    ipc_gen::Spec {
        parts: 1_000,
        layers: 4,
        seed: 11,
    }
}

/// The Cadence bars' design: ten pages of a hundred chained resistors,
/// R1 to R1000, the board's designators.
fn edif_spec() -> edif_gen::Spec {
    edif_gen::Spec {
        pages: 10,
        resistors: 100,
        split: false,
    }
}

/// Design 1145's Altium bar held for IPC-2581 (ryueda 11.E): a generated
/// board of 1,000 parts on four layers read and mapped to the import
/// model within 5 s, the worst of three with RYUEDA_BARS=1, else the
/// median, ten times looser; on one thread and on eight, the same model.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn an_ipc2581_board_of_1000_parts_reads_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let (xml, _) = ipc_gen::write(dir.path(), &ipc_spec());
    let read = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let t = Instant::now();
            let (m, _) = ryueda::ipc2581::read(&xml, &ryu_session::job::Job::default()).unwrap();
            (t.elapsed(), m)
        })
    };
    let mut rounds = Vec::new();
    let (_, one) = read(1);
    for _ in 0..3 {
        let (t, m) = read(8);
        assert!(m == one, "eight threads read another model than one");
        rounds.push(t);
    }
    let b = one.boards.values().next().expect("a board");
    assert_eq!(b.placements.len(), 1_000, "every part placed");
    println!(
        "a 1,000-part IPC-2581 board read and mapped: {rounds:?} ({})",
        machine()
    );
    in_time!(
        judged(&rounds, strict()) < bar(Duration::from_secs(5)),
        "{rounds:?}"
    );
}

/// Design 1145's bars held for Cadence (ryueda 11.E): the 1,000-part
/// board alone, and the 1,000-part EDIF design with it (`--pcb`), each
/// imported from nothing through a warm daemon within 10 s and updated
/// after one value changed (a part moved on the board, a resistor's
/// value in the design) within 2 s: the worst of three with
/// RYUEDA_BARS=1, else the median, ten times looser.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn cadence_imports_and_updates_within_their_bars() {
    let mut imports: BTreeMap<&str, Vec<Duration>> = BTreeMap::new();
    let mut updates: BTreeMap<&str, Vec<Duration>> = BTreeMap::new();
    for _ in 0..3 {
        for what in ["board", "design"] {
            let dir = tempfile::tempdir().unwrap();
            let src = dir.path().join("src");
            std::fs::create_dir_all(&src).unwrap();
            let (xml, _) = ipc_gen::write(&src, &ipc_spec());
            let (edf, _) = edif_gen::write(&src, &edif_spec());
            let proj = dir.path().join("p");
            std::fs::create_dir_all(&proj).unwrap();
            let run = dir.path().join("run");
            let ryueda = warm(&proj, &run, dir.path());
            ryueda(&["init"]);
            ryueda(&["info"]);
            let args: Vec<&str> = match what {
                "board" => vec!["import", "design", xml.to_str().unwrap()],
                _ => vec![
                    "import",
                    "design",
                    edf.to_str().unwrap(),
                    "--pcb",
                    xml.to_str().unwrap(),
                ],
            };
            let t = Instant::now();
            let a = ryueda(&args);
            imports.entry(what).or_default().push(t.elapsed());
            let placed = a["written"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|x| x.as_str().unwrap().contains("/placements/"))
                .count();
            assert_eq!(placed, 1_000, "{what}: every part placed");
            let name = a["name"].as_str().unwrap().to_owned();
            // One value changed: R1 moved on the board, R1's value in the
            // design.
            let (file, from, to) = match what {
                "board" => (&xml, "refDes=\"R1\" ", "refDes=\"R1\" "),
                _ => (&edf, "(string \"1K\")", "(string \"2K2\")"),
            };
            let text = std::fs::read_to_string(file).unwrap();
            let text = if what == "board" {
                let at = text.find(from).unwrap();
                let loc = at + text[at..].find("<Location x=\"").unwrap() + "<Location x=\"".len();
                format!("{}1{}", &text[..loc], &text[loc..])
            } else {
                assert!(text.contains(from));
                text.replacen(from, to, 1)
            };
            std::fs::write(file, text).unwrap();
            let t = Instant::now();
            let u = ryueda(&["import", "update", &name]);
            updates.entry(what).or_default().push(t.elapsed());
            assert!(!u["changed"].as_array().unwrap().is_empty(), "{what}: {u}");
            ryueda(&["daemon", "stop"]);
        }
    }
    let strict = strict();
    for what in ["board", "design"] {
        let (i, u) = (&imports[what], &updates[what]);
        println!(
            "a 1,000-part Cadence {what} imported through a warm daemon: {i:?}, updated after one value changed: {u:?} ({})",
            machine()
        );
        in_time!(
            judged(i, strict) < bar(Duration::from_secs(10)),
            "{what}: {i:?}"
        );
        in_time!(
            judged(u, strict) < bar(Duration::from_secs(2)),
            "{what}: {u:?}"
        );
    }
}

/// The consortium's testcase1 (58.6 MB, 1,656 components; pinned, needs
/// scripts/fetch-import-corpus.sh) read and mapped: timed and printed,
/// not judged.
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn testcase1_is_timed() {
    let file = std::env::var_os("RYUEDA_IMPORT_CORPUS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/import-corpus")
        })
        .join("cadence/testcase1/testcase1-RevC-full.xml");
    if !file.is_file() {
        if std::env::var_os("RYUEDA_REQUIRE_IPC2581").is_some() {
            panic!("no {}: run scripts/fetch-import-corpus.sh", file.display());
        }
        println!("testcase1: not fetched, skipped");
        return;
    }
    let t = Instant::now();
    let (m, _) = ryueda::ipc2581::read(&file, &ryu_session::job::Job::default()).unwrap();
    let b = m.boards.values().next().expect("a board");
    println!(
        "testcase1 read and mapped in {:?}: {} placements, {} tracks, {} vias, {} pours ({})",
        t.elapsed(),
        b.placements.len(),
        b.tracks.len(),
        b.vias.len(),
        b.pours.len(),
        machine()
    );
}

/// Design 1144's testbench bars (ryueda 12.C), in milliseconds: each set
/// from a first measurement on a quiet machine (`uptime`'s load under 1,
/// nothing else building: `RYUEDA_BARS=1 cargo test -p ryueda --release
/// --test bar testbench -- --test-threads=1 --nocapture` prints each
/// time), twice the slowest of its three rounds rounded up to the next
/// 10 ms, and recorded with the machine it was measured on. Unset, the
/// test prints its times and fails saying so.
///
/// The breakout's I²C transient (`support/breakout_sim.rs`): two lines
/// over 40 µs, about 4,000 points.
///
/// Measured 2026-12-11 on cox-worker-5 (Intel Core Ultra 7 265KF, 8 CPUs
/// in the container, 32 GB; load 1.82), release, at 8f18f9660:
/// 13.18, 12.50 and 14.12 ms.
const I2C_BAR_MS: Option<u64> = Some(30);
/// The Sallen-Key's AC sweep (`support/sallen_key.rs`): 401 frequencies.
///
/// Measured 2026-12-11 on cox-worker-5 (Intel Core Ultra 7 265KF, 8 CPUs
/// in the container, 32 GB; load 1.82), release, at 8f18f9660:
/// 5.45, 5.81 and 5.33 ms.
const SALLEN_KEY_BAR_MS: Option<u64> = Some(20);
/// A 1,000-element RC ladder's transient ([`ladder_script`]): ryu-spice's
/// own bar's circuit, through ryueda.
///
/// Measured 2026-12-11 on cox-worker-5 (Intel Core Ultra 7 265KF, 8 CPUs
/// in the container, 32 GB; load 1.82), release, at 8f18f9660:
/// 30.86, 31.31 and 31.18 ms.
const LADDER_BAR_MS: Option<u64> = Some(70);

/// A warm daemon's `ryueda`, as [`warm`] returns it.
type Ryueda<'a> = dyn Fn(&[&str]) -> serde_json::Value + 'a;

/// Times `sim run <sim>` through a warm daemon over three rounds, each in
/// a folder, daemon and disk cache of its own, so every round runs the
/// engine: `setup` writes the project (after `init`), and a `netlist` of
/// `design` warms the session's flattening first. Returns the rounds and
/// the last answer.
fn sim_rounds(
    setup: &dyn Fn(&Path, &Ryueda),
    design: &str,
    sim: &str,
) -> (Vec<Duration>, serde_json::Value) {
    let mut rounds = Vec::new();
    let mut last = serde_json::Value::Null;
    for _ in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        std::fs::create_dir_all(&board).unwrap();
        let run = dir.path().join("run");
        let cache = dir.path().join("cache").to_str().unwrap().to_owned();
        let ryueda = warm_with(
            &board,
            &run,
            dir.path(),
            vec![("RYUEDA_CACHE_DIR".to_owned(), cache)],
        );
        ryueda(&["init"]);
        setup(&board, &ryueda);
        ryueda(&["netlist", design]);
        let t = Instant::now();
        last = ryueda(&["sim", "run", sim]);
        rounds.push(t.elapsed());
        ryueda(&["daemon", "stop"]);
    }
    (rounds, last)
}

/// A testbench bar's verdict: `rounds` judged ([`judged`]) against the
/// bar `ms`, which must have been measured.
fn sim_bar(what: &str, rounds: &[Duration], ms: Option<u64>) {
    println!(
        "{what} through sim run on a warm daemon: {rounds:?} ({})",
        machine()
    );
    let ms = ms.unwrap_or_else(|| {
        panic!(
            "{what}'s bar is unset: measure it on a quiet machine with RYUEDA_BARS=1 cargo test \
             -p ryueda --release --test bar testbench -- --test-threads=1 --nocapture, and set \
             it to twice the slowest round, rounded up to the next 10 ms"
        )
    });
    let got = judged(rounds, strict());
    in_time!(got < bar(Duration::from_millis(ms)), "{rounds:?}");
}

/// The breakout's I²C transient through `sim run` on a warm daemon
/// (design 1144's bar, ryueda 12.C): its two rise times measured.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_breakouts_i2c_testbench_runs_within_its_bar() {
    let setup = |board: &Path, ryueda: &Ryueda| {
        for (path, text) in breakout::footprints()
            .into_iter()
            .chain(breakout_sim::files())
        {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for args in breakout::script().into_iter().chain(breakout_sim::script()) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&args);
        }
    };
    let (rounds, ran) = sim_rounds(&setup, "board", "i2c");
    assert_eq!(ran["passed"], true, "{}", ran["measures"]);
    sim_bar("the breakout's I2C transient", &rounds, I2C_BAR_MS);
}

/// The Sallen-Key's AC sweep through `sim run` on a warm daemon (design
/// 1144's bar, ryueda 12.C): its gains and bandwidth measured.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_sallen_keys_testbench_runs_within_its_bar() {
    let setup = |board: &Path, ryueda: &Ryueda| {
        for (path, text) in sallen_key::files() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for args in sallen_key::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&args);
        }
    };
    let (rounds, ran) = sim_rounds(&setup, "sk", "ac");
    assert_eq!(ran["passed"], true, "{}", ran["measures"]);
    sim_bar("the Sallen-Key's AC sweep", &rounds, SALLEN_KEY_BAR_MS);
}

/// A ladder of 500 RC stages (a 1 kΩ resistor, then 1 pF to ground) as
/// a design: block `st` one stage between ports IN and OUT, `x10` ten of
/// them in a chain, `x100` ten of those, and the root `ladder` five, from
/// net N0 to N5; and testbench `step`: 1 V stepped into N0 at 0, 100 µs
/// printed every microsecond, N5 probed. ryu-spice's own bar's circuit
/// (`crates/ryu-spice/tests/bar.rs`), whose far end ends at 0.5246 V.
fn ladder_script() -> Vec<Vec<String>> {
    let s = |list: &[&str]| -> Vec<String> { list.iter().map(|x| (*x).to_owned()).collect() };
    let mut out = vec![
        s(&[
            "symbol",
            "create",
            "R",
            "--id",
            "r",
            "--ops",
            &draw::resistor(),
        ]),
        s(&[
            "symbol",
            "create",
            "C",
            "--id",
            "c",
            "--ops",
            &draw::capacitor(),
        ]),
        s(&[
            "libcomp", "create", "R 1k", "--id", "r_1k", "--symbol", "r", "--prefix", "R",
            "--value", "1k",
        ]),
        s(&[
            "libcomp", "create", "C 1p", "--id", "c_1p", "--symbol", "c", "--prefix", "C",
            "--value", "1pF",
        ]),
        s(&["rail", "add", "GND", "--id", "gnd"]),
        s(&["block", "create", "Stage", "--id", "st"]),
        s(&[
            "block",
            "edit",
            "st",
            "--add-port",
            "IN:passive",
            "--add-port",
            "OUT:passive",
        ]),
        s(&["component", "add", "st", "--of", "r_1k", "--id", "r1"]),
        s(&["component", "add", "st", "--of", "c_1p", "--id", "c1"]),
        s(&["connect", "st/r1/1", "port:IN"]),
        s(&["connect", "st/r1/2", "port:OUT"]),
        s(&["connect", "st/c1/1", "port:OUT"]),
        s(&["connect", "st/c1/2", "rail:GND"]),
    ];
    // A chain of `n` of `child` in `block`, between its ports IN and OUT
    // (`ports`), else between nets N0 and N<n>.
    let mut chain = |block: &str, name: &str, child: &str, n: usize, ports: bool| {
        out.push(s(&["block", "create", name, "--id", block]));
        if ports {
            out.push(s(&[
                "block",
                "edit",
                block,
                "--add-port",
                "IN:passive",
                "--add-port",
                "OUT:passive",
            ]));
        }
        let node = |k: usize| -> String {
            match (ports, k) {
                (true, 0) => "port:IN".to_owned(),
                (true, k) if k == n => "port:OUT".to_owned(),
                _ => format!("N{k}"),
            }
        };
        for k in 0..=n {
            if !node(k).starts_with("port:") {
                out.push(s(&[
                    "net",
                    "add",
                    block,
                    &format!("N{k}"),
                    "--id",
                    &format!("n{k}"),
                ]));
            }
        }
        for k in 0..n {
            out.push(s(&[
                "instance",
                "add",
                block,
                "--of",
                child,
                "--id",
                &format!("x{k}"),
                "--port",
                &format!("IN={}", node(k)),
                "--port",
                &format!("OUT={}", node(k + 1)),
            ]));
        }
    };
    chain("x10", "Ten", "st", 10, true);
    chain("x100", "Hundred", "x10", 10, true);
    chain("ladder", "Ladder", "x100", 5, false);
    out.push(s(&[
        "design", "create", "Ladder", "--root", "ladder", "--id", "ladder",
    ]));
    let ops = serde_json::json!([
        {"op": "add", "source": "v1", "kind": "v", "at": ["n0", "rail:gnd"],
         "wave": {"pulse": ["0", "1 V", "0", "1 ns", "1 ns", "1 s", "2 s"]}},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "100 us", "step": "1 us"},
        {"op": "add", "probe": "far", "net": "n5"}
    ])
    .to_string();
    out.push(s(&[
        "sim", "create", "Step", "--design", "ladder", "--ground", "rail:gnd", "--id", "step",
        "--ops", &ops,
    ]));
    out
}

/// A 1,000-element RC ladder's transient through `sim run` on a warm
/// daemon (design 1144's bar, ryueda 12.C): ryu-spice's own bar's
/// circuit, end to end through ryueda (flattened from 500 placements,
/// built, run and answered).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_1000_element_rc_ladders_testbench_runs_within_its_bar() {
    let setup = |_: &Path, ryueda: &Ryueda| {
        for args in ladder_script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&args);
        }
    };
    let (rounds, ran) = sim_rounds(&setup, "ladder", "step");
    assert_eq!(ran["inferred"].as_array().unwrap().len(), 1_000);
    let far = ran["analyses"][0]["probes"]["far"].as_array().unwrap();
    let end = far.last().unwrap().as_f64().unwrap();
    assert!((end - 0.5246).abs() < 1e-3, "v(n5) ends at {end}");
    sim_bar(
        "a 1,000-element RC ladder's transient",
        &rounds,
        LADDER_BAR_MS,
    );
}

/// Design 1144's channel bar (ryueda 12.D), in milliseconds, set as the
/// testbench bars are: the RP2040's USB channel (`support/usb_si.rs`), its
/// pair from the USB-C's Touchstone file to R5 and R6, S-parameters and TDR
/// at 2,001 points, through `board si run` on a warm daemon.
///
/// Measured 2026-12-13 on cox-worker-5 (Intel Core Ultra 7 265KF, 8 CPUs
/// in the container, 32 GB; load 0.77 to 0.98 before each run), release,
/// at e63bc8c79, three runs of three rounds: 40.85, 35.00 and 34.34 ms;
/// 34.97, 36.79 and 39.85 ms; 37.45, 35.97 and 35.88 ms.
const USB_CHANNEL_BAR_MS: Option<u64> = Some(90);

/// The RP2040's USB channel through `board si run` on a warm daemon
/// (design 1144's bar, ryueda 12.D): the board replayed once, then three
/// rounds each on a daemon and disk cache of its own, its board check
/// warmed by `board drc`, so every round builds the network.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_rp2040s_usb_channel_runs_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let run = dir.path().join("run");
    let cache = |k: usize| {
        dir.path()
            .join(format!("cache{k}"))
            .to_str()
            .unwrap()
            .to_owned()
    };
    {
        let ryueda = warm_with(
            &board,
            &run,
            dir.path(),
            vec![("RYUEDA_CACHE_DIR".to_owned(), cache(9))],
        );
        ryueda(&["init"]);
        for (path, text) in rp2040_parts::footprints()
            .into_iter()
            .chain(usb_si::files())
        {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let id = rp2040_board::BOARD;
        for args in rp2040::script()
            .into_iter()
            .chain(rp2040_parts::script())
            .chain(rp2040_board::script())
            .chain(usb_si::script(id))
        {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&args);
        }
        ryueda(&["daemon", "stop"]);
    }
    let mut rounds = Vec::new();
    let mut last = serde_json::Value::Null;
    for k in 0..3 {
        let ryueda = warm_with(
            &board,
            &run,
            dir.path(),
            vec![("RYUEDA_CACHE_DIR".to_owned(), cache(k))],
        );
        ryueda(&["board", "drc", rp2040_board::BOARD]);
        let t = Instant::now();
        last = ryueda(&[
            "board",
            "si",
            "run",
            rp2040_board::BOARD,
            "--channel",
            "usb",
        ]);
        rounds.push(t.elapsed());
        ryueda(&["daemon", "stop"]);
    }
    assert_eq!(last["channels"][0]["band"]["points"], 2001, "{last}");
    println!(
        "the RP2040's USB channel through board si run on a warm daemon: {rounds:?} ({})",
        machine()
    );
    let ms = USB_CHANNEL_BAR_MS.unwrap_or_else(|| {
        panic!(
            "the USB channel's bar is unset: measure it on a quiet machine with RYUEDA_BARS=1 \
             cargo test -p ryueda --release --test bar usb_channel -- --test-threads=1 \
             --nocapture, and set it to twice the slowest round, rounded up to the next 10 ms"
        )
    });
    in_time!(
        judged(&rounds, strict()) < bar(Duration::from_millis(ms)),
        "{rounds:?}"
    );
}

/// Design 1144's power-integrity bar (ryueda 12.E), in milliseconds, set
/// as the channel's is: the buck's rails (`buck_board::pi`), the 3V3
/// rail's 3 A over its pour to the 1 mV refinement and the 5V rail's,
/// and C1 to C3's decoupling loops, through `board pi run` on a warm
/// daemon.
///
/// Measured 2026-12-13 on cox-worker-5 (Intel Core Ultra 7 265KF, 8 CPUs,
/// 32 GB; load 0.92 to 0.97 before each run), release, at b19be217d,
/// three runs of three rounds: 209.23, 192.66 and 192.43 ms; 206.85,
/// 196.78 and 196.65 ms; 191.53, 203.94 and 192.86 ms.
const BUCK_PI_BAR_MS: Option<u64> = Some(420);

/// The buck's rails through `board pi run` on a warm daemon (design 1144's
/// bar, ryueda 12.E): the board replayed once, then three rounds each on
/// a daemon of its own, its board check warmed by `board drc`, so every
/// round meshes and solves.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_bucks_ir_drop_runs_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let run = dir.path().join("run");
    let id = buck_board::BOARD;
    {
        let ryueda = warm(&board, &run, dir.path());
        ryueda(&["init"]);
        for (path, text) in buck_parts::footprints() {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for args in buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
            .chain(buck_board::pi())
        {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&args);
        }
        ryueda(&["daemon", "stop"]);
    }
    let mut rounds = Vec::new();
    let mut last = serde_json::Value::Null;
    for _ in 0..3 {
        let ryueda = warm(&board, &run, dir.path());
        ryueda(&["board", "drc", id]);
        let t = Instant::now();
        last = ryueda(&["board", "pi", "run", id]);
        rounds.push(t.elapsed());
        ryueda(&["daemon", "stop"]);
    }
    assert_eq!(
        (&last["passed"], &last["rails"][0]["solved"]),
        (&serde_json::json!(true), &serde_json::json!(true)),
        "{last}"
    );
    println!(
        "the buck's rails through board pi run on a warm daemon: {rounds:?} ({})",
        machine()
    );
    let ms = BUCK_PI_BAR_MS.unwrap_or_else(|| {
        panic!(
            "the buck's PI bar is unset: measure it on a quiet machine with RYUEDA_BARS=1 \
             cargo test -p ryueda --release --test bar bucks_ir_drop -- --test-threads=1 \
             --nocapture, and set it to twice the slowest round, rounded up to the next 10 ms"
        )
    });
    in_time!(
        judged(&rounds, strict()) < bar(Duration::from_millis(ms)),
        "{rounds:?}"
    );
}

/// Design 1144's review bar (ryueda 12.F), in milliseconds: the RP2040's
/// review brief with its board (its review data and the round's faults
/// seeded), through `review brief` on a warm daemon: twice the slowest
/// round, rounded up to the next 10 ms.
///
/// Measured 2026-12-14 on cox-worker-5 (Intel Core Ultra 7 265KF, 8 CPUs;
/// load 2.77 to 3.26 before each run, left from the build), release, at
/// dab02dfe6, three runs of three rounds: 140.12, 146.68 and 159.34 ms;
/// 158.54, 156.26 and 140.00 ms; 147.73, 140.92 and 157.09 ms.
const REVIEW_BRIEF_BAR_MS: Option<u64> = Some(320);

/// The RP2040's review brief on a warm daemon (design 1144's bar, ryueda
/// 12.F): the board replayed and seeded once, then three rounds each on a
/// daemon and disk cache of its own, its board check warmed by `board
/// drc` (which fails on the faults, as it must), so every round
/// flattens, checks, runs the channels and rails and writes the brief.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_rp2040s_review_brief_within_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let run = dir.path().join("run");
    let cache = |k: usize| {
        dir.path()
            .join(format!("cache{k}"))
            .to_str()
            .unwrap()
            .to_owned()
    };
    let id = rp2040_board::BOARD;
    {
        let ryueda = warm_with(
            &board,
            &run,
            dir.path(),
            vec![("RYUEDA_CACHE_DIR".to_owned(), cache(9))],
        );
        ryueda(&["init"]);
        for (path, text) in rp2040_parts::footprints()
            .into_iter()
            .chain(usb_si::files())
        {
            let at = board.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        for args in rp2040::script()
            .into_iter()
            .chain(rp2040_parts::script())
            .chain(rp2040_board::script())
            .chain(usb_si::script(id))
            .chain(review_round::rp2040(id))
        {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&args);
        }
        review_round::adjustable_symbol(&board);
        for args in review_round::faults(id) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&args);
        }
        ryueda(&["daemon", "stop"]);
    }
    let mut rounds = Vec::new();
    let mut last = serde_json::Value::Null;
    for k in 0..3 {
        let ryueda = warm_with(
            &board,
            &run,
            dir.path(),
            vec![("RYUEDA_CACHE_DIR".to_owned(), cache(k))],
        );
        // DRC fails on the round's faults (C11 moved, the stub): it runs
        // only to warm the board's check, so its answer is the envelope.
        let drc = warm_envelope(
            &board,
            &run,
            dir.path(),
            &[("RYUEDA_CACHE_DIR".to_owned(), cache(k))],
            &["board", "drc", id],
        );
        assert_eq!(drc["error"]["code"], "check_failed", "{drc}");
        let t = Instant::now();
        last = ryueda(&["review", "brief", "--board", id]);
        rounds.push(t.elapsed());
        ryueda(&["daemon", "stop"]);
    }
    assert!(
        last["checklists"]["findings"].as_array().unwrap().len() >= 10,
        "{}",
        last["checklists"]
    );
    println!(
        "the RP2040's review brief on a warm daemon: {rounds:?} ({})",
        machine()
    );
    let ms = REVIEW_BRIEF_BAR_MS.unwrap_or_else(|| {
        panic!(
            "the review brief's bar is unset: measure it on a quiet machine with RYUEDA_BARS=1 \
             cargo test -p ryueda --release --test bar review_brief -- --test-threads=1 \
             --nocapture, and set it to twice the slowest round, rounded up to the next 10 ms"
        )
    });
    in_time!(
        judged(&rounds, strict()) < bar(Duration::from_millis(ms)),
        "{rounds:?}"
    );
}

/// #1593's bar: `libcomp create --from` through a warm daemon, the
/// regulator's family symbol found among every library KiCad 9.0.9 has
/// (the pinned corpus laid out as an install, after
/// `scripts/fetch-kicad.sh`; the fixture KiCad without it, unless
/// `RYUEDA_REQUIRE_KICAD=1`), as a dry run so each call makes the same part: under 1 s.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_part_is_made_from_lcsc_under_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let corpus = std::env::var_os("RYUEDA_KICAD_CORPUS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/kicad"));
    let install = dir.path().join("kicad");
    let full = cfg!(unix)
        && ["symbols", "footprints", "packages3D"]
            .iter()
            .all(|l| corpus.join(format!("kicad-{l}-9.0.9")).is_dir());
    assert!(
        full || std::env::var("RYUEDA_REQUIRE_KICAD").as_deref() != Ok("1"),
        "no KiCad 9.0.9 in {}: run scripts/fetch-kicad.sh",
        corpus.display()
    );
    let kicad = if full {
        std::fs::create_dir_all(&install).unwrap();
        #[cfg(unix)]
        for (from, to) in [
            ("kicad-symbols-9.0.9", "symbols"),
            ("kicad-footprints-9.0.9", "footprints"),
            ("kicad-packages3D-9.0.9", "3dmodels"),
        ] {
            std::os::unix::fs::symlink(corpus.join(from), install.join(to)).unwrap();
        }
        install
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad-lib")
    };
    let cache = dir.path().join("cache");
    ryueda_parts::jlc::sync::sync(
        &ryueda_parts::jlc::testing::fake("2026-11-06T11:33:30+00:00"),
        ryueda_parts::jlc::testing::BASE,
        &cache.join("parts").join("jlc"),
        1_793_964_810,
        &Default::default(),
        &mut |_, _, _| Ok(()),
    )
    .unwrap();
    let board = dir.path().join("p");
    std::fs::create_dir_all(&board).unwrap();
    let run = dir.path().join("run");
    let env = vec![
        ("RYUEDA_CACHE_DIR".to_owned(), cache.display().to_string()),
        ("RYUEDA_NOW".to_owned(), "1793964810".to_owned()),
        (
            ryueda_parts::kicad::INSTALLS_VAR.to_owned(),
            kicad.display().to_string(),
        ),
    ];
    let ryueda = warm_with(&board, &run, dir.path(), env);
    ryueda(&["init"]);
    // KiCad 9.0.9 has no TPS7A20; its AP2112K-3.3 is a family match in
    // the same SOT-23-5 for a part number of KiCad's whole set.
    let mut args = vec![
        "libcomp",
        "create",
        "ldo",
        "--from",
        "lcsc:C5446",
        "--dry-run",
    ];
    if full {
        args.extend(["--mpn", "AP2112K-3.3TRG1"]);
    }
    // The daemon warmed by a first call.
    let first = ryueda(&args);
    assert_eq!(first["made"]["symbol"]["from"], "kicad", "{first}");
    let worst = (0..5)
        .map(|_| {
            let t = Instant::now();
            ryueda(&args);
            t.elapsed()
        })
        .max()
        .unwrap();
    eprintln!(
        "libcomp create --from (KiCad {}), warm, worst of five: {worst:?}",
        if full { "9.0.9" } else { "fixture" }
    );
    in_time!(worst < bar(Duration::from_secs(1)), "{worst:?}");
}

/// The rail migration's shape (#1592) as `n` ops on the routed breakout
/// in `board`: a rail `mig` added, then each of the board's tracks, vias
/// and pours on a rail re-netted to it and back, and each 3V3 pin moved
/// to it and back, over and over until there are `n`. Every op is a real
/// write.
fn migration_ops(board: &Path, n: usize) -> Vec<serde_json::Value> {
    use serde_json::json;
    let id = breakout_board::BOARD;
    let mut there_and_back: Vec<(serde_json::Value, serde_json::Value)> = Vec::new();
    for kind in ["tracks", "vias", "pours"] {
        let dir = board.join("boards").join(id).join(kind);
        let Ok(list) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<_> = list.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
            let Some(net) = v["net"].as_str().filter(|n| n.starts_with("rail:")) else {
                continue;
            };
            let item = f.file_stem().unwrap().to_string_lossy().into_owned();
            let (method, key) = match kind {
                "tracks" => ("board.track.edit", "track"),
                "vias" => ("board.via.edit", "via"),
                _ => ("board.pour.edit", "pour"),
            };
            let to =
                |n: &str| json!({"method": method, "params": {"board": id, key: item, "net": n}});
            there_and_back.push((to("rail:mig"), to(net)));
        }
    }
    for (pin, net) in breakout::connections() {
        if net == "rail:3V3" {
            let to = |n: &str| json!({"method": "connect", "params": {"pin": pin, "net": n}});
            there_and_back.push((to("rail:mig"), to(net)));
        }
    }
    assert!(!there_and_back.is_empty());
    let mut ops = vec![json!({"method": "rail.add", "params": {"name": "MIG", "id": "mig"}})];
    let mut i = 0;
    while ops.len() + 2 <= n {
        let (a, b) = &there_and_back[i % there_and_back.len()];
        ops.push(a.clone());
        ops.push(b.clone());
        i += 1;
    }
    ops
}

/// ryueda 15.B (design 1366): the rail migration's shape at scale, 1,000
/// writes as one batch through a warm daemon, and the same as single
/// requests through one stdio session.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_thousand_op_batch_and_a_thousand_request_session_are_within_their_bars() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in breakout::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in breakout::script()
        .into_iter()
        .chain(breakout_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let ops = migration_ops(&board, 1000);
    let file = dir.path().join("ops.json");
    std::fs::write(&file, serde_json::to_vec(&json!({"ops": ops})).unwrap()).unwrap();
    // Warm: one read answered.
    ryueda(&["board", "status", breakout_board::BOARD]);
    let t = Instant::now();
    let v = ryueda(&["batch", file.to_str().unwrap(), "--allow-errors"]);
    let batch = t.elapsed();
    assert_eq!(v["ops"].as_array().map(Vec::len), Some(ops.len()), "{v}");
    ryueda(&["undo"]);
    let lines: String = ops
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let mut params = o["params"].clone();
            params["allow_errors"] = json!(true);
            format!(
                "{}\n",
                json!({"jsonrpc": "2.0", "id": i, "method": o["method"], "params": params})
            )
        })
        .collect();
    let mut cmd = Command::cargo_bin("ryueda").unwrap();
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(&board)
        .env("RYUEDA_RUNTIME_DIR", &run)
        .env("RYUEDA_CONFIG_DIR", dir.path().join("config"))
        .env("RYUEDA_IDLE_TIMEOUT", "120")
        .env_remove("RYUEDA_NO_DAEMON");
    let t = Instant::now();
    let out = cmd
        .args(["session", "--stdio"])
        .write_stdin(lines)
        .output()
        .unwrap();
    let session = t.elapsed();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    let refused: Vec<&str> = text
        .lines()
        .filter(|l| {
            serde_json::from_str::<serde_json::Value>(l).map_or(true, |v| v.get("error").is_some())
        })
        .collect();
    assert!(refused.is_empty(), "{:?}", &refused[..refused.len().min(3)]);
    assert_eq!(text.lines().count(), ops.len());
    println!(
        "#1592's migration, {} ops: one batch {batch:?}; one stdio session of single requests {session:?}",
        ops.len()
    );
    if let Some(line) = batch_judged(batch, strict(), cfg!(target_os = "linux")) {
        println!("{line}");
    }
    if let Some(line) = session_judged(session, strict(), cfg!(target_os = "linux")) {
        println!("{line}");
    }
    // Where a write's freshness check spends (#1750, ryucad 52.G): the
    // watch's barrier and the stat sweep, apart. Printed, never asserted.
    println!(
        "  {}",
        refresh_split(&ryueda(&["daemon", "status", "--timings"]))
    );
    ryueda(&["daemon", "stop"]);
}

/// A 1,000-op batch (ryueda 15.B): the 1 s target, since twice
/// davids-m4's worst (699 ms) passes it; cox-worker-5, quiet, measured 238
/// to 252 ms. Judged on Linux alone, like the session (`batch_judged`).
const BATCH_BAR: Duration = Duration::from_millis(1_000);
/// The same 1,000 as single requests through one stdio session, judged
/// on Linux alone, at the 10 s target (the coxswain's ruling in plan
/// 1486's addendum); cox-worker-5, quiet, measured 1.26 to 1.31 s.
const SESSION_BAR: Duration = Duration::from_millis(10_000);

/// The stages of a timed read (ryueda 26.A), from the `RYUEDA_PROFILE`
/// file the daemon appended to, and what the request didn't spend: the
/// client's start, its connection and the transport. Printed, never
/// asserted, so the next creep names its stage in the log.
/// The guard on a redraw's work (ryueda 26.A): the read lints only the
/// sheet it draws, once, never the whole layout, and reads the project's
/// revisions once. Counted from the daemon's stage lines, so it holds on
/// any machine and any build.
fn derived_once(profile: &Path) {
    let text = std::fs::read_to_string(profile).unwrap_or_default();
    let count = |stage: &str| {
        let line = format!("ryueda profile {stage} ");
        text.lines().filter(|l| l.starts_with(&line)).count()
    };
    let counts = [
        ("lint.sheet", count("lint.sheet")),
        ("lint.whole", count("lint.whole")),
        ("scene.revisions", count("scene.revisions")),
    ];
    assert_eq!(
        counts,
        [("lint.sheet", 1), ("lint.whole", 0), ("scene.revisions", 1)],
        "the redraw derived something it doesn't draw:\n{text}"
    );
}

fn print_stages(profile: &Path, total: Duration) {
    let text = std::fs::read_to_string(profile).unwrap_or_default();
    let mut request = None;
    println!("  stages of the timed read:");
    for l in text.lines() {
        println!("    {l}");
        if let Some(ms) = l.strip_prefix("ryueda profile request ") {
            request = ms.trim().parse::<f64>().ok();
        }
    }
    if let Some(ms) = request {
        println!(
            "    client and transport: {:.3} ms",
            total.as_secs_f64() * 1e3 - ms
        );
    }
}

/// The freshness checks' split from `daemon status --timings` (#1750):
/// the watch's barrier (`session.watch`), the checks of each kind, and the
/// `refresh.scan` phase and `refresh.reads` count, one line.
fn refresh_split(status: &serde_json::Value) -> String {
    let w = &status["session"]["watch"];
    let m = &status["timings"]["methods"];
    let n = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0);
    let scans = n(&m["refresh.scan"]["count"]);
    let scan_ms = n(&m["refresh.scan"]["held_ms"]);
    format!(
        "refresh split: barrier {:.1} ms (longest {:.2} ms, {} barriers); checks: {} full, {} narrowed, {} writing; \
         refresh.scan {scans} x, {scan_ms:.1} ms ({:.3} ms each); refresh.reads {}",
        n(&w["barrier_ms"]),
        n(&w["barrier_max_ms"]),
        w["barriers"],
        w["full_checks"],
        w["narrowed_checks"],
        w["write_checks"],
        if scans > 0.0 { scan_ms / scans } else { 0.0 },
        m["refresh.reads"]["count"],
    )
}

#[test]
fn the_refresh_split_reads_the_status_and_its_timings() {
    let line = refresh_split(&serde_json::json!({
        "session": {"watch": {"barrier_ms": 23.5, "barrier_max_ms": 1.25, "barriers": 2,
                              "full_checks": 1, "narrowed_checks": 2, "write_checks": 3}},
        "timings": {"methods": {"refresh.scan": {"count": 4, "held_ms": 8.0},
                                "refresh.reads": {"count": 5}}},
    }));
    assert_eq!(
        line,
        "refresh split: barrier 23.5 ms (longest 1.25 ms, 2 barriers); checks: 1 full, 2 narrowed, 3 writing; \
         refresh.scan 4 x, 8.0 ms (2.000 ms each); refresh.reads 5"
    );
}

/// The batch bar: judged on Linux (asserted with `RYUEDA_BARS=1`, else a
/// warning ten times over), printed elsewhere as indicative, as the session's is
/// (#2057). Hosted macOS runners stalled twice in a row on it, 21.1 s and
/// 23.6 s (nightlies 51557338592 and 51669000237), where the same runner
/// class measured 443 ms on release/0.13 and `bars.yml` measures about
/// 220 ms on Linux at the same commits: no code regression. Returns the
/// line to print, if any.
fn batch_judged(got: Duration, strict: bool, linux: bool) -> Option<String> {
    if linux {
        let says = format!("one batch {got:?} against {BATCH_BAR:?}");
        missed(got < bar_of(BATCH_BAR, strict), strict, &says)
    } else {
        Some(format!(
            "  indicative, not asserted off Linux: one batch {got:?} against {BATCH_BAR:?} \
             (judged on Linux; hosted macOS runners stall on it, #2057)"
        ))
    }
}

#[test]
fn the_batch_bar_is_asserted_on_linux_and_printed_elsewhere() {
    let slow = Duration::from_secs(24);
    assert!(
        batch_judged(slow, true, false)
            .unwrap()
            .contains("indicative")
    );
    assert_eq!(batch_judged(Duration::from_millis(300), true, true), None);
    assert!(
        batch_judged(slow, false, true)
            .unwrap()
            .contains("::warning")
    );
    assert!(std::panic::catch_unwind(|| batch_judged(slow, true, true)).is_err());
}

/// The session bar: judged on Linux (asserted with `RYUEDA_BARS=1`, else a
/// warning ten times over), printed elsewhere as indicative (the coxswain's
/// 2026-12-17 ruling). On macOS each write's freshness check used to pay
/// ryu-session's write barrier (#1373, ryucad 47), about 23 ms a write on
/// davids-m4 (sessions of 27.1 to 27.6 s); since ryucad 52.G (#1750) a
/// writing check there waits for no marker, and davids-m4 measured 4.6 to
/// 4.8 s. `batch` is still the bulk path. Returns the line to print, if
/// any.
fn session_judged(got: Duration, strict: bool, linux: bool) -> Option<String> {
    if linux {
        let says = format!("one stdio session {got:?} against {SESSION_BAR:?}");
        missed(got < bar_of(SESSION_BAR, strict), strict, &says)
    } else {
        Some(format!(
            "  indicative, not asserted off Linux: one stdio session {got:?} against {SESSION_BAR:?} \
             (judged on Linux; macOS measured 4.6 to 4.8 s on davids-m4 after ryucad 52.G, #1750)"
        ))
    }
}

#[test]
fn the_session_bar_is_asserted_on_linux_and_printed_elsewhere() {
    let slow = Duration::from_secs(39);
    assert!(
        session_judged(slow, true, false)
            .unwrap()
            .contains("indicative")
    );
    assert_eq!(session_judged(Duration::from_secs(3), true, true), None);
    let over = Duration::from_secs(101);
    assert!(
        session_judged(over, false, true)
            .unwrap()
            .contains("::warning")
    );
    assert!(std::panic::catch_unwind(|| session_judged(slow, true, true)).is_err());
}

/// Design 1357's bar (ryueda 20.E): the buck's default fabrication
/// document built warm (`board document show` through a warm daemon)
/// under 200 ms, worst of five after a first.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn the_bucks_fabrication_document_builds_warm_under_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    let id = buck_board::BOARD;
    ryueda(&["board", "document", "create", id, "--type", "fabrication"]);
    ryueda(&["board", "document", "show", id, "fab"]);
    let rounds: Vec<Duration> = (0..5)
        .map(|_| {
            let t = Instant::now();
            ryueda(&["board", "document", "show", id, "fab"]);
            t.elapsed()
        })
        .collect();
    let got = judged(&rounds, strict());
    println!("buck: fabrication document show, warm: {got:?} ({rounds:?})");
    in_time!(got < bar(Duration::from_millis(200)), "{got:?}");
}

/// Design 1357's bars on the scale board with 10,000 parts (100 channels
/// of 100), every fourth on the bottom, with designators (Q2128 of plan
/// 20.E): its assembly document's first build under 2 s, a warm show
/// under 250 ms and its PDF under 0.5 s, through a warm daemon whose
/// board shapes `board drc` built first.
#[test]
#[ignore = "release, a quiet machine: cargo test -p ryueda --release --test bar -- --ignored"]
fn the_scale_boards_assembly_document() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    let spec = board_gen::Spec {
        channels: 100,
        bottom_every: 4,
        designators: true,
        ..board_gen::Spec::scale()
    };
    board_gen::write(&board, &spec);
    board_gen::age(&board);
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let ryueda = warm(&board, &run, dir.path());
    ryueda(&["board", "drc", "main"]);
    let t = Instant::now();
    let made = ryueda(&["board", "document", "create", "main", "--type", "assembly"]);
    let cold = t.elapsed();
    assert_eq!(made["document"], "asm", "{made}");
    let time = |args: &[&str]| -> Vec<Duration> {
        (0..5)
            .map(|_| {
                let t = Instant::now();
                ryueda(args);
                t.elapsed()
            })
            .collect()
    };
    let show = time(&["board", "document", "show", "main", "asm"]);
    let pdf = time(&[
        "board", "document", "export", "main", "asm", "--out", "a.pdf",
    ]);
    let (s, p) = (judged(&show, strict()), judged(&pdf, strict()));
    println!(
        "scale board ({} parts): assembly document cold {cold:?}, show {s:?} ({show:?}), pdf {p:?} ({pdf:?})",
        spec.count()
    );
    in_time!(cold < bar(Duration::from_secs(2)), "cold {cold:?}");
    in_time!(s < bar(Duration::from_millis(250)), "show {s:?}");
    in_time!(p < bar(Duration::from_millis(500)), "pdf {p:?}");
}

/// The blocks `ids` of `p`, each laid out as its files have it.
fn laid_blocks(
    p: &ryueda::project::Project,
    ids: &[&str],
) -> Vec<(ryueda::design::BlockFiles, ryueda::schem::Laid)> {
    ids.iter()
        .map(|id| {
            let b = p.conn.blocks[&ryueda::id::Id::parse(id, "block").unwrap()].clone();
            let l = ryueda::schem::lay(p, &b, None, &[], ryusch::input::Relayout::None).unwrap();
            (b, l)
        })
        .collect()
}

/// Rule findings judged warm, as a daemon's describe and lint judge them
/// after the first: the rules read and the netlist flattened once (the
/// session's caches), every given block laid out once beforehand; the
/// rounds' times, eleven of judging every block.
fn rule_rounds(
    p: &ryueda::project::Project,
    laid: &[(ryueda::design::BlockFiles, ryueda::schem::Laid)],
) -> (Vec<Duration>, usize) {
    let judge = || {
        laid.iter()
            .map(|(b, l)| ryueda::rulelang::block_findings(p, b, l, None).len())
            .sum::<usize>()
    };
    let found = judge(); // warm
    // The built-in correctness rules (ryueda 18.E) judge inside the bar:
    // their findings are among the rounds', so a bar can't pass by
    // skipping them.
    let builtins = laid
        .iter()
        .flat_map(|(b, l)| ryueda::rulelang::block_findings(p, b, l, None))
        .filter(|f| f.code.starts_with("sch_") && ryueda::correct::rule(&f.code).is_some())
        .count();
    assert!(builtins > 0, "the built-ins judged inside the bar");
    let rounds = (0..11)
        .map(|_| {
            let start = Instant::now();
            assert_eq!(judge(), found);
            start.elapsed()
        })
        .collect();
    (rounds, found)
}

/// `lint.json` turning `sch_testpoint_missing` on, as `lint configure
/// --severity sch_testpoint_missing=warning` writes it, so all twelve
/// built-in correctness rules judge (ryueda 18.E).
fn every_builtin_on(board: &std::path::Path) {
    std::fs::write(
        board.join("lint.json"),
        r#"{"format":1,"kind":"ryueda.lint","severity":{"sch_testpoint_missing":"warning"}}"#,
    )
    .unwrap();
}

/// Design 1360's (plan 18.D) first rule bar: 200 mixed rules (naming,
/// electrical, placement and text) judged warm on the RP2040 within 50 ms.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn two_hundred_rules_judge_the_rp2040_within_the_bar() {
    let dir = rules::project("rp2040");
    rules::write_mixed(&dir, 200);
    every_builtin_on(&dir);
    let p = ryueda::project::Project::load(&dir).unwrap();
    assert_eq!(ryueda::rulelang::project_faults(&p), vec![]);
    assert_eq!(ryueda::rulelang::cache::layers(&p, None).rules.len(), 200);
    let (rounds, found) = rule_rounds(&p, &laid_blocks(&p, &["mitayi"]));
    let got = judged(&rounds, strict());
    println!("200 rules on the RP2040: {found} findings, judged {got:?} of {rounds:?} (bar 50 ms)");
    assert!(found > 0);
    in_time!(got < bar(Duration::from_millis(50)), "{got:?}");
}

/// The second: 20 of the same rules over design 157's 10,000-occurrence
/// project, both its blocks judged warm within 1 s.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn rules_judge_the_ten_thousand_occurrence_project_within_the_bar() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    generated::write(&board, 100, 100);
    rules::write_mixed(&board, 20);
    every_builtin_on(&board);
    let p = ryueda::project::Project::load(&board).unwrap();
    assert_eq!(ryueda::rulelang::project_faults(&p), vec![]);
    let laid = laid_blocks(&p, &["ch", "top"]);
    let design = ryueda::id::Id::parse("d", "design").unwrap();
    assert_eq!(
        ryueda::netlist::flattened(&p, &design)
            .unwrap()
            .occurrences
            .len(),
        10_000
    );
    let (rounds, found) = rule_rounds(&p, &laid);
    let got = judged(&rounds, strict());
    println!(
        "20 rules on 10,000 occurrences: {found} findings, judged {got:?} of {rounds:?} (bar 1 s)"
    );
    in_time!(got < bar(Duration::from_secs(1)), "{got:?}");
}

/// Design 1361's mesh bars (ryueda 19.F), through a warm daemon whose
/// parts cache starts empty, the models meshed by the built ryucad: the
/// buck's models meshed cold (reported only), then a cached mesh served
/// by `board model-mesh` in 20 ms, worst of five after a first. The
/// times include the CLI's start.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test bar"
)]
fn a_cached_mesh_is_served_within_its_bar() {
    let ryucad = ryucad::ryucad_exe();
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    git(&board, &["init", "-q"]);
    let run = dir.path().join("run");
    let env = vec![
        ("RYUCAD_EXE".to_owned(), ryucad.display().to_string()),
        (
            "RYUEDA_CACHE_DIR".to_owned(),
            dir.path().join("cache").display().to_string(),
        ),
    ];
    let ryueda = warm_with(&board, &run, dir.path(), env);
    ryueda(&["init"]);
    for (path, text) in buck_models::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for (path, bytes) in buck_models::models() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, bytes).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&args);
    }
    // Cold: `--out` waits for every model's mesh.
    let t = Instant::now();
    let a = ryueda(&["board", "model3d", buck_board::BOARD, "--out", "m3"]);
    let cold = t.elapsed();
    let meshes = a["meshes"].as_array().unwrap();
    assert!(
        !meshes.is_empty() && meshes.iter().all(|m| m["state"] == "cached"),
        "{a}"
    );
    let key = meshes[0]["key"].as_str().unwrap().to_owned();
    let ask = ["board", "model-mesh", key.as_str(), "--out", "one.mesh"];
    ryueda(&ask);
    let bytes = std::fs::read(board.join("one.mesh")).unwrap();
    assert!(!bytes.is_empty());
    let mut rounds = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        ryueda(&ask);
        rounds.push(t.elapsed());
        assert_eq!(std::fs::read(board.join("one.mesh")).unwrap(), bytes);
    }
    println!(
        "the buck's {} models meshed cold by {}: {cold:?} (reported only); a cached mesh through a warm daemon: worst {:?}, rounds {rounds:?}",
        meshes.len(),
        ryucad.display(),
        rounds.iter().max().unwrap()
    );
    ryueda(&["daemon", "stop"]);
    let judged = judged(&rounds, strict());
    in_time!(judged <= bar(Duration::from_millis(20)), "{rounds:?}");
}
