//! Design review on the corpus (design 1144, ryueda 12.F): the RP2040's
//! review data on the clean board gives only its own findings, and each
//! of the review round's eight seeded faults appears in its brief. Release
//! only, as the board's replay is.

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/projects.rs"]
mod projects;
#[path = "support/review_round.rs"]
mod review_round;
#[path = "support/rp2040.rs"]
mod rp2040;
#[path = "support/rp2040_board.rs"]
mod rp2040_board;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;
#[path = "support/usb_si.rs"]
mod usb_si;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::path::Path;

fn ryueda(dir: &Path, args: &[&str]) -> Value {
    let v = envelope(dir, args);
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// `ryueda args` in `dir`, its whole envelope, whether it succeeded or not.
fn envelope(dir: &Path, args: &[&str]) -> Value {
    let mut cmd = Command::cargo_bin("ryueda").unwrap();
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    cmd.current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "review")
        .env("RYUEDA_CONFIG_DIR", dir.join("..").join("config"))
        .env("RYUEDA_CACHE_DIR", dir.join("..").join("cache"));
    for v in ryueda_parts::distributor::env_vars() {
        cmd.env_remove(v);
    }
    // No KiCad of this machine's: a scenario sets its own.
    for v in ryueda_parts::kicad::env_vars() {
        cmd.env_remove(v);
    }
    cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
    let out = cmd.args(args).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

fn run(dir: &Path, script: Vec<Vec<String>>) {
    for args in script {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(dir, &args);
    }
}

/// The RP2040 routed, its channels, and its review data.
fn rp2040_project(dir: &Path) -> std::path::PathBuf {
    let id = rp2040_board::BOARD;
    projects::make_rp2040(
        dir,
        &|d, a| {
            ryueda(d, a);
        },
        usb_si::files(),
        usb_si::script(id)
            .into_iter()
            .chain(review_round::rp2040(id))
            .collect(),
    )
}

/// Each finding's code, and what it names (its message's first word).
fn codes(brief: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut take = |list: &Value| {
        for f in list.as_array().into_iter().flatten() {
            if f["waived"].is_null() {
                out.push((
                    f["code"].as_str().unwrap().to_owned(),
                    f["message"].as_str().unwrap().to_owned(),
                ));
            }
        }
    };
    take(&brief["checklists"]["findings"]);
    take(&brief["board"]["si"]);
    take(&brief["board"]["pi"]["findings"]);
    out
}

/// What the clean RP2040's brief says passed (ryueda 22.F, #1558): each
/// built-in check's passed references, ERC's nets and pins judged, and
/// with its board, PI's rails and each unsolved one's setup. Run on the round's clean brief, so
/// the project is built once.
fn the_brief_says_what_passed(clean: &Value) {
    let cov = |code: &str| -> Value {
        clean["checklists"]["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["code"] == code)
            .cloned()
            .unwrap_or_else(|| panic!("{code}: {clean}"))
    };
    let regs = cov("review_regulator_caps");
    assert_eq!(regs["passed"].as_array().unwrap().len(), 1, "{regs}");
    assert_eq!(regs["findings"], 0, "{regs}");
    let esd = cov("review_connector_esd");
    assert_eq!(esd["findings"], 6, "{esd}");
    for c in clean["checklists"]["coverage"].as_array().unwrap() {
        assert_eq!(
            c["judged"].as_u64().unwrap(),
            c["passed"].as_array().unwrap().len() as u64 + c["findings"].as_u64().unwrap(),
            "{c}"
        );
    }
    let all = &clean["coverage"];
    assert_eq!(
        all["erc"]["nets_judged"].as_u64().unwrap(),
        clean["nets"].as_array().unwrap().len() as u64,
        "{all}"
    );
    assert!(all["erc"]["pins_judged"].as_u64().unwrap() > 0, "{all}");
    assert_eq!(all["checklists"]["findings"], 6, "{all}");
    // The RP2040's board has no PI intent: no rail is solved, and each
    // unsolved rail is setup to do, not a finding on the board.
    let pi = &all["board"]["pi"];
    let (rails, solved) = (
        pi["rails"].as_u64().unwrap(),
        pi["solved"].as_u64().unwrap(),
    );
    assert!(rails > 0 && solved <= rails, "{all}");
    let setup = clean["board"]["pi"]["setup"].as_array().unwrap();
    assert_eq!(setup.len() as u64, rails - solved, "{setup:?}");
    assert!(all["board"]["drc"]["pads"].as_u64().unwrap() > 0, "{all}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test design_review"
)]
fn the_rp2040s_review_round_finds_every_seeded_fault() {
    let dir = tempfile::tempdir().unwrap();
    let rp = rp2040_project(dir.path());
    let id = rp2040_board::BOARD;
    // Clean: the checklists find only the USB connectors' missing ESD
    // parts (none is fitted), and every check judged what it should.
    let clean = ryueda(&rp, &["review", "brief", "--board", id]);
    let found: Vec<String> = clean["checklists"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        found.iter().all(|c| c == "review_connector_esd") && found.len() == 6,
        "{found:?}"
    );
    let judged = |code: &str| -> u64 {
        clean["checklists"]["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["code"] == code)
            .and_then(|c| c["judged"].as_u64())
            .unwrap_or(0)
    };
    for (code, n) in [
        ("review_reset_floating", 1),
        ("review_regulator_caps", 1),
        ("review_crystal_load", 1),
        ("review_usb_c_cc", 2),
        ("review_led_current", 1),
    ] {
        assert_eq!(judged(code), n, "{code}");
    }
    the_brief_says_what_passed(&clean);
    // RUN has the RP2040's on-chip pull-up: skipped, and said so.
    let reset = clean["checklists"]["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["code"] == "review_reset_floating")
        .unwrap();
    assert_eq!(reset["skipped"][0]["ref"], "pico:u3/26", "{reset}");
    let pi_clean: Vec<String> = clean["board"]["pi"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "pi_decoupling_far")
        .map(|f| f["message"].as_str().unwrap().to_owned())
        .collect();
    // Since ryueda 16.K's re-route (#1883) C13's way to its ground is short
    // too: the clean board has none.
    assert_eq!(pi_clean, Vec::<String>::new());
    // The round's copy: its eight faults.
    review_round::adjustable_symbol(&rp);
    run(&rp, review_round::faults(id));
    let seeded = ryueda(&rp, &["review", "brief", "--board", id]);
    let got = codes(&seeded);
    let has = |code: &str, says: &str| {
        assert!(
            got.iter().any(|(c, m)| c == code && m.contains(says)),
            "{code} {says}: {got:#?}"
        )
    };
    has("review_bus_pullup", "I2C0_SCL");
    has("review_reset_floating", "U2/3 (EN)");
    has("review_regulator_caps", "U2's output");
    has("review_crystal_load", "Y1's load is 55 pF");
    has("si_stub", "via/stubv");
    has("review_connector_esd", "USB_D+");
    has("review_divider_ratio", "2.484 V");
    has("pi_decoupling_far", "C11");
    // Every finding names objects that exist: a recorded review takes its
    // references as they are.
    let p = ryueda::project::Project::load(&rp).unwrap();
    let design = p.conn.designs.keys().next().unwrap().clone();
    for f in seeded["checklists"]["findings"].as_array().unwrap() {
        let refs: Vec<String> = f["refs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            ryueda::dreview::record::unresolved(&p, &design, &refs),
            Vec::<&String>::new(),
            "{f}"
        );
    }
    // A finding may name the board's objects as its DRC and SI findings
    // do (the round's first agent couldn't): the stub's via and a pad of
    // C11 resolve, a via the board doesn't have and a net on the board
    // don't, and the via deleted leaves the finding stale.
    ryueda(&rp, &["review", "record", "add", "--id", "r1"]);
    let finding = |refs: &[&str]| -> Value {
        let mut args = vec!["review", "record", "finding", "r1", "--code", "review_note"];
        for r in refs {
            args.extend(["--ref", r]);
        }
        args.extend(["--message", "the stub"]);
        envelope(&rp, &args)
    };
    let via = format!("{id}:via/stubv");
    let pad = format!("{id}:C11/2");
    let f = finding(&[&via, &pad]);
    assert_eq!(f["ok"], true, "{f}");
    // As DRC's and ERC's findings name them too (the round's second
    // agent): an unplaced part on the board (R20 is the I²C fault's) and
    // a library component.
    // A net by its name (ryueda 18.B), recorded by its flattened ID.
    let f = finding(&["I2C0_SCL"]);
    assert_eq!(f["ok"], true, "{f}");
    let fid = f["result"]["finding"].as_str().unwrap();
    let refs = &f["result"]["record"]["findings"][fid]["refs"];
    let stored = refs[0].as_str().unwrap();
    assert!(stored.starts_with(&format!("{design}:")), "{f}");
    let nl = ryueda::netlist::flatten(&p, &design).unwrap();
    assert!(
        nl.nets
            .iter()
            .any(|n| n.id == stored && n.name == "I2C0_SCL"),
        "{f}"
    );
    // A block's net by its name, `<block>/<NAME>`, is recorded by its ID
    // too, so a rename keeps it (#1757).
    let (bid, nid) = p
        .conn
        .blocks
        .iter()
        .find_map(|(bid, b)| {
            b.net("I2C0_SCL")
                .ok()
                .flatten()
                .map(|n| (bid.to_string(), n.to_string()))
        })
        .unwrap();
    let f = finding(&[&format!("{bid}/I2C0_SCL")]);
    assert_eq!(f["ok"], true, "{f}");
    let fid = f["result"]["finding"].as_str().unwrap();
    let stored = &f["result"]["record"]["findings"][fid]["refs"][0];
    assert_eq!(stored, &json!(format!("{bid}/{nid}")), "{f}");
    let unplaced = format!("{id}:R20");
    let f = finding(&[&unplaced, "lib/self/libcomp/c_0_1uf"]);
    assert_eq!(f["ok"], true, "{f}");
    for bad in [
        format!("{id}:via/nope"),
        format!("{id}:net:usb_d+"),
        format!("{id}:R99"),
        "nope:via/stubv".to_owned(),
        "lib/self/libcomp/nope".to_owned(),
    ] {
        let e = finding(&[&bad]);
        assert_eq!(e["error"]["code"], "ref_unresolved", "{bad}: {e}");
    }
    ryueda(&rp, &["board", "via", "delete", id, "stubv"]);
    let c = envelope(&rp, &["check"]);
    let review = &c["result"]["review"];
    assert!(
        review
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "review_stale" && f["details"]["refs"] == json!([via])),
        "{c}"
    );
}

/// `near` on the RP2040 (ryueda 22.F, #1559): each IOVDD pin of U3 has a
/// 100 nF capacitor on its net within 8 mm by its loop on the routed
/// board (its loops, the way back to a ground via included, are 4.9 to
/// 7.2 mm); C10, the nearest to U3/42 by its loop since 16.K's re-route,
/// moved 20 mm away lengthens it (5.41 to 5.89 mm), another capacitor on
/// the net standing in; without a board the check is skipped `no_board`.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test design_review"
)]
fn the_rp2040s_decoupling_is_near_its_pins() {
    let dir = tempfile::tempdir().unwrap();
    let rp = rp2040_project(dir.path());
    let id = rp2040_board::BOARD;
    std::fs::create_dir_all(rp.join("review/checklists")).unwrap();
    std::fs::write(
        rp.join("review/checklists/decoupling.json"),
        json!({"kind": "ryueda.checklist", "format": 1, "name": "Decoupling", "checks": [
            {"id": "vdd_near", "message": "IOVDD has 100 nF within 8 mm by its loop",
             "select": {"refdes": "U3", "pin_name": "IOVDD"},
             "require": {"near": {"category": "capacitor", "min": "100nF", "max": "100nF",
                                  "on": "same_net", "within_mm": "8", "by": "loop"}}},
            // Tighter than any loop: its findings say each pin's distance.
            {"id": "tight", "message": "IOVDD has 100 nF within 1 mm by its loop",
             "select": {"refdes": "U3", "pin_name": "IOVDD"},
             "require": {"near": {"category": "capacitor", "min": "100nF", "max": "100nF",
                                  "on": "same_net", "within_mm": "1", "by": "loop"}}}]})
        .to_string(),
    )
    .unwrap();
    let cov = |v: &Value| -> Value {
        v["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["code"] == "review_checklist:decoupling/vdd_near")
            .cloned()
            .unwrap_or_else(|| panic!("{v}"))
    };
    let near = |v: &Value| -> Vec<Value> {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["details"]["check"] == "vdd_near")
            .cloned()
            .collect()
    };
    let unmeasured = ryueda(&rp, &["review", "checklist", "run"]);
    let c = cov(&unmeasured);
    assert_eq!(c["judged"], 0, "{c}");
    let skipped = c["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 6, "{c}");
    assert!(skipped.iter().all(|s| s["reason"] == "no_board"), "{c}");
    let measured = ryueda(&rp, &["review", "checklist", "run", "--board", id]);
    let c = cov(&measured);
    assert_eq!(c["judged"], 6, "{c}");
    assert_eq!(near(&measured), Vec::<Value>::new(), "{c}");
    // U3/42's loop to its nearest capacitor, from the tight check.
    let pin42 = |v: &Value| -> Value {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["details"]["check"] == "tight"
                    && f["message"].as_str().unwrap().contains("(U3/42:")
            })
            .cloned()
            .unwrap_or_else(|| panic!("{v}"))
    };
    let before = pin42(&measured);
    assert_eq!(before["details"]["nearest"], "pico:c10", "{before}");
    // C10 serves U3/42: 20 mm away, its pin's loop is long. Every IOVDD
    // capacitor is on the one net, so the nearest other one stands in.
    ryueda(
        &rp,
        &[
            "board",
            "place",
            id,
            "C10",
            "--at",
            "40.3,13.6",
            "--allow-errors",
        ],
    );
    let moved = ryueda(&rp, &["review", "checklist", "run", "--board", id]);
    let after = pin42(&moved);
    assert_ne!(after["details"]["nearest"], "pico:c10", "{after}");
    let mm = |f: &Value| f["details"]["distance_mm"].as_f64().unwrap();
    assert!(mm(&after) > mm(&before), "{before} {after}");
    assert_eq!(after["details"]["by"], "loop", "{after}");
    // Another stands in within 8 mm: the looser check still holds.
    assert_eq!(near(&moved), Vec::<Value>::new());
}

/// A rail its setup can't solve (ryueda 22.F, #1559's neighbour): the
/// buck's board before its PI intent has rails with no sources, listed
/// under `board.pi.setup` with the command that supplies them, apart from
/// `board.pi.findings`; given the intent, none is left.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test design_review"
)]
fn pi_setup_findings_stand_apart_in_the_brief() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("buck");
    projects::make_buck(&board, &|d, a| {
        ryueda(d, a);
    });
    let id = buck_board::BOARD;
    let b = ryueda(&board, &["review", "brief", "--board", id]);
    let setup = b["board"]["pi"]["setup"].as_array().unwrap();
    assert!(!setup.is_empty(), "{}", b["board"]["pi"]);
    for f in setup {
        assert_eq!(f["code"], "pi_no_data", "{f}");
        assert_eq!(f["details"]["setup"], true, "{f}");
        let hint = f["details"]["hint"].as_str().unwrap();
        assert!(hint.contains("ryueda "), "{f}");
    }
    assert!(
        setup.iter().any(|f| f["details"]["hint"]
            .as_str()
            .unwrap()
            .contains("pi.sources")),
        "{setup:?}"
    );
    assert!(
        b["board"]["pi"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["code"] != "pi_no_data"),
        "{}",
        b["board"]["pi"]
    );
    run(&board, buck_board::pi());
    let b = ryueda(&board, &["review", "brief", "--board", id]);
    assert_eq!(
        b["board"]["pi"]["setup"],
        serde_json::json!([]),
        "{}",
        b["board"]["pi"]
    );
}

/// The buck with a second design of the same root block, `two` (#1563).
fn buck_with_two_designs(dir: &Path) -> std::path::PathBuf {
    let board = dir.join("buck");
    projects::make_buck(&board, &|d, a| {
        ryueda(d, a);
    });
    ryueda(
        &board,
        &["design", "create", "Two", "--root", "buck", "--id", "two"],
    );
    board
}

/// `review brief --design two --board <the buck's board>` is refused: the
/// board is design `supply`'s (#1563).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test design_review"
)]
fn a_brief_refuses_another_designs_board() {
    let dir = tempfile::tempdir().unwrap();
    let board = buck_with_two_designs(dir.path());
    let id = buck_board::BOARD;
    let v = envelope(
        &board,
        &["review", "brief", "--design", "two", "--board", id],
    );
    assert_eq!(v["ok"], false, "{v}");
    let e = &v["error"];
    assert_eq!(e["code"], "invalid_param", "{e}");
    assert_eq!(e["details"]["param"], "board", "{e}");
    assert_eq!(e["details"]["board"], id, "{e}");
    assert_eq!(e["details"]["value"], "two", "{e}");
    assert_eq!(e["details"]["wanted"], "supply", "{e}");
}

/// `review brief --board` alone briefs the board's design, even in a
/// project of two designs (#1563).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test design_review"
)]
fn a_brief_takes_the_design_from_its_board() {
    let dir = tempfile::tempdir().unwrap();
    let board = buck_with_two_designs(dir.path());
    let id = buck_board::BOARD;
    let alone = ryueda(&board, &["review", "brief", "--board", id]);
    let named = ryueda(
        &board,
        &["review", "brief", "--design", "supply", "--board", id],
    );
    assert_eq!(alone, named);
    assert_eq!(
        alone["board"]["board"],
        format!("board/{id}"),
        "{}",
        alone["board"]
    );
}
