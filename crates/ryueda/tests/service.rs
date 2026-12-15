//! What the hosted review service reads from ryueda (design 667, plan
//! 8.A): every answer's schema, `version`'s probe, `diff`'s sheets,
//! framed renders, `git attributes` and `resolve`, both ways where a
//! request (in process and through the daemon).

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/gitrepo.rs"]
mod gitrepo;
use gitrepo::*;

use serde_json::{Value, json};
use std::path::Path;

/// `ryueda` that must succeed: its result.
fn ok(dir: &Path, run: &Path, daemon: bool, args: &[&str]) -> Value {
    let (code, v) = ryueda(dir, run, daemon, args);
    assert_eq!(code, 0, "{args:?}: {v}");
    v["result"].clone()
}

#[test]
fn version_says_the_schema_of_its_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    std::fs::create_dir_all(dir.path().join("p")).unwrap();
    let v = ok(&dir.path().join("p"), &run, false, &["version"]);
    assert_eq!(v["schema_outputs"], 2, "{v}");
    assert_eq!(v["schema_outputs"], json!(ryueda::OUTPUT_SCHEMA));
}

/// `check`'s report says its schema whether it passed or failed (the
/// report in `check_failed`'s details), at the working files, at a
/// revision and with `--against`.
#[test]
fn check_reports_say_their_schema() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        for args in [
            vec!["check", "--offline"],
            vec!["check", "--offline", "--rev", "HEAD"],
            vec!["check", "--offline", "--against", "HEAD"],
        ] {
            let (code, v) = ryueda(&board, &run, daemon, &args);
            let report = if code == 0 {
                &v["result"]
            } else {
                assert_eq!(v["error"]["code"], "check_failed", "{args:?}: {v}");
                &v["error"]["details"]["report"]
            };
            assert_eq!(report["schema"], ryueda::OUTPUT_SCHEMA, "{args:?}: {v}");
        }
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// The answers the service reads through the server say their schema:
/// diff (plain and --netlist), release list, render (plain and
/// --compare), at the working files and at a revision. (`merge status`
/// refuses outside a merge: `tests/merge.rs` asserts its schema.)
#[test]
fn server_answers_say_their_schema() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        ok(
            &board,
            &run,
            daemon,
            &["component", "edit", "breakout/r1", "--value", "10k"],
        );
        for args in [
            vec!["diff"],
            vec!["diff", "--netlist", "--from", "HEAD", "--to", "working"],
            vec!["release", "list"],
            vec!["render", "--out", "x.svg"],
            vec!["render", "--rev", "HEAD", "--out", "x.svg"],
            vec!["render", "--compare", "HEAD", "--out", "x.svg"],
        ] {
            let v = ok(&board, &run, daemon, &args);
            assert_eq!(v["schema"], ryueda::OUTPUT_SCHEMA, "{args:?}: {v}");
        }
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn scene_says_its_schema() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    for daemon in [false, true] {
        let v = ok(&board, &run, daemon, &["scene", "--block", "breakout"]);
        assert_eq!(v["schema"], ryueda::OUTPUT_SCHEMA, "{}", v["schema"]);
    }
    ryueda(&board, &run, true, &["daemon", "stop"]);
}

/// `diff --netlist` lists the sheets a change touched, counted as
/// `render --compare` marks them; an untouched block's sheets aren't
/// listed.
#[test]
fn diff_lists_the_sheets_a_change_touched() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        ok(
            &board,
            &run,
            daemon,
            &["component", "edit", "breakout/r1", "--value", "10k"],
        );
        ok(
            &board,
            &run,
            daemon,
            &["place", "breakout", "--move", "shift J1 right 4"],
        );
        let d = ok(
            &board,
            &run,
            daemon,
            &["diff", "--netlist", "--from", "HEAD"],
        );
        let sheets = d["sheets"].as_array().unwrap_or_else(|| panic!("{d}"));
        assert!(
            sheets.iter().all(|s| s["block"] != "sensor"),
            "the sensor didn't change: {d}"
        );
        let s = sheets
            .iter()
            .find(|s| s["block"] == "breakout")
            .unwrap_or_else(|| panic!("{d}"));
        assert_eq!(
            (&s["design"], &s["status"]),
            (&json!("board"), &json!("changed")),
            "{s}"
        );
        assert!(
            s["changed"].as_u64().unwrap() >= 1 && s["moved"].as_u64().unwrap() >= 1,
            "{s}"
        );
        // The same counts as the compare's strip.
        let sheet = s["sheet"].as_str().unwrap();
        let r = ok(
            &board,
            &run,
            daemon,
            &[
                "render",
                "--block",
                "breakout",
                "--compare",
                "HEAD",
                "--out",
                "c.svg",
            ],
        );
        assert_eq!(
            r["changed"][sheet],
            json!(format!(
                "Against HEAD: {} added, {} changed, {} moved, {} removed",
                s["added"], s["changed"], s["moved"], s["removed"]
            )),
            "{r} {s}"
        );
        // Without --netlist: no sheets.
        assert!(ok(&board, &run, daemon, &["diff"]).get("sheets").is_none());
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// The four numbers of an SVG's viewBox.
fn view_box(svg: &str) -> [f64; 4] {
    let at = svg.find("viewBox=\"").unwrap() + 9;
    let end = at + svg[at..].find('"').unwrap();
    let n: Vec<f64> = svg[at..end]
        .split(' ')
        .map(|x| x.parse().unwrap())
        .collect();
    [n[0], n[1], n[2], n[3]]
}

/// A fitted before and after framed by each other crop alike, to a box
/// holding both unframed ones; framed by itself alone, a render is as
/// unframed.
#[test]
fn framed_renders_line_up() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        ok(
            &board,
            &run,
            daemon,
            &["place", "breakout", "--move", "shift J1 right 8"],
        );
        let svg = |args: &[&str]| {
            let mut all = vec![
                "render", "--block", "breakout", "--sheet", "s1", "--fit", "--out", "x.svg",
            ];
            all.extend_from_slice(args);
            ok(&board, &run, daemon, &all);
            std::fs::read_to_string(board.join("x.svg")).unwrap()
        };
        let (head, base) = (svg(&[]), svg(&["--rev", "HEAD"]));
        let head_f = svg(&["--frame", "HEAD"]);
        let base_f = svg(&["--rev", "HEAD", "--frame", "working"]);
        let (h, b, hf, bf) = (
            view_box(&head),
            view_box(&base),
            view_box(&head_f),
            view_box(&base_f),
        );
        assert_ne!(h, b, "the move changes what is drawn");
        assert_eq!(hf, bf, "framed together, they crop alike");
        let right = |v: [f64; 4]| v[0] + v[2];
        let bottom = |v: [f64; 4]| v[1] + v[3];
        assert!(
            hf[0] <= h[0].min(b[0]) && hf[1] <= h[1].min(b[1]),
            "{hf:?} {h:?} {b:?}"
        );
        assert!(right(hf) >= right(h).max(right(b)) && bottom(hf) >= bottom(h).max(bottom(b)));
        assert_eq!(svg(&["--frame", "working"]), head, "framed by itself alone");
        // --compare framed by the base: the same view as the plain framed head.
        let cmp = svg(&["--compare", "HEAD", "--frame", "HEAD"]);
        assert_eq!(view_box(&cmp), hf);
        // --frame without --fit is a usage error.
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &[
                "render", "--sheet", "s1", "--frame", "HEAD", "--out", "x.svg",
            ],
        );
        assert_eq!((code, &v["error"]["code"]), (2, &json!("usage")), "{v}");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// Over the protocol, as the daemon answers it, `render`'s `frame` with
/// `fit` false is `invalid_param` on `frame` (the CLI's `--frame` needs
/// `--fit`), at the working files, at a revision and with `compare`; with
/// `fit` it renders.
#[test]
fn a_frame_without_fit_is_refused_over_the_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let mut slot = None;
    let mut ask = |params: Value| {
        let req = ryueda::proto::Request::from_rpc("render", Some(params)).unwrap();
        ryueda::server::handle_safely(&mut slot, None, None, &board, req)
    };
    for extra in [
        json!({}),
        json!({"rev": "HEAD"}),
        json!({"compare": "HEAD"}),
    ] {
        let mut params = json!({"block": "breakout", "sheet": "s1", "frame": ["HEAD"]});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let e = ask(params.clone()).expect_err("frame without fit refuses");
        assert_eq!(e.code, ryueda::error::Code::InvalidParam, "{extra}: {e:?}");
        assert_eq!(e.details["param"], "frame", "{extra}: {e:?}");
        params["fit"] = json!(true);
        assert!(ask(params).is_ok(), "{extra}: framed with fit renders");
    }
}

/// `git attributes` answers the lines ryueda's driver needs: every line
/// `init` writes into a project's .gitattributes, and nothing else.
#[test]
fn git_attributes_are_the_lines_init_writes() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(top.join("board")).unwrap();
    git(&top, &["init", "-q"]);
    ok(&top.join("board"), &run, false, &["init"]);
    // Outside any project, as the service asks it.
    let v = ok(dir.path(), &run, false, &["git", "attributes"]);
    assert_eq!(v["schema"], ryueda::OUTPUT_SCHEMA);
    let lines: Vec<&str> = v["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    assert_eq!(lines, ryueda::drivers::LINES.to_vec());
    let written = std::fs::read_to_string(top.join("board/.gitattributes")).unwrap();
    for l in &lines {
        assert!(written.lines().any(|w| w == *l), "{l} in {written}");
    }
}

/// `resolve` at the working files and at a revision: what a delete took
/// away is gone at working and stands at HEAD; a block the design no
/// longer places, a design that's gone; a malformed anchor refuses.
#[test]
fn resolve_says_what_stands() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        ok(
            &board,
            &run,
            daemon,
            &["component", "delete", "breakout/c3"],
        );
        let anchors = [
            "board:breakout/r1",
            "board:breakout/c3",
            "board:sensor/u1",
            "board:breakout/sheet:s1",
            "board:gone/x",
            "nodesign:breakout/r1",
        ];
        let mut args = vec!["resolve"];
        args.extend(anchors);
        let v = ok(&board, &run, daemon, &args);
        assert_eq!(v["schema"], ryueda::OUTPUT_SCHEMA);
        let r = v["refs"].as_array().unwrap();
        assert_eq!(r.len(), anchors.len());
        assert_eq!(
            (&r[0]["stands"], &r[0]["sheet"]),
            (&json!(true), &json!("s1")),
            "{v}"
        );
        assert_eq!(r[1]["gone"], true, "{v}");
        assert_eq!(r[2]["stands"], true, "{v}");
        assert_eq!(
            (&r[3]["stands"], &r[3]["kind"]),
            (&json!(true), &json!("sheet")),
            "{v}"
        );
        assert_eq!(r[4]["removed_in"], "block", "{v}");
        assert_eq!(r[5]["removed_in"], "design", "{v}");
        // The box is scene's box for the same owner.
        let scene = ok(
            &board,
            &run,
            daemon,
            &["scene", "--block", "breakout", "--sheet", "s1"],
        );
        let owner = scene["owners"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["ref"] == "breakout/r1")
            .unwrap();
        assert_eq!(r[0]["box"], owner["box"]);
        // At HEAD the deleted component stands.
        let at = ok(
            &board,
            &run,
            daemon,
            &["resolve", "board:breakout/c3", "--rev", "HEAD"],
        );
        assert_eq!(
            (
                &at["refs"][0]["stands"],
                at["commit"].as_str().map(str::len)
            ),
            (&json!(true), Some(40)),
            "{at}"
        );
        // A path with no design: refused.
        let (code, e) = ryueda(&board, &run, daemon, &["resolve", "breakout/r1"]);
        assert_eq!(
            (code, &e["error"]["code"], &e["error"]["details"]["param"]),
            (1, &json!("invalid_param"), &json!("ref")),
            "{e}"
        );
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// A board in the breakout's project, R1 placed, committed: what the
/// board tests of ryupdm 9.A start from.
fn board_in_git(top: &Path, run: &Path, daemon: bool) -> std::path::PathBuf {
    let board = breakout_in_git(top, run);
    ok(
        &board,
        run,
        daemon,
        &[
            "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
        ],
    );
    ok(
        &board,
        run,
        daemon,
        &["board", "place", "main", "R1", "--at", "10,10"],
    );
    git(top, &["add", "-A"]);
    git(top, &["commit", "-qm", "board"]);
    board
}

/// The board answers the service reads say their schema (ryupdm 9.A):
/// `board list` and `board render`, at the working files, at a revision
/// and compared; `board scene` already did.
#[test]
fn board_answers_say_their_schema() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = board_in_git(&top, &run, daemon);
        for args in [
            vec!["board", "list"],
            vec!["board", "list", "--rev", "HEAD"],
            vec!["board", "render", "main", "--out", "x.svg"],
            vec!["board", "render", "main", "--out", "x.png"],
            vec!["board", "render", "main", "--rev", "HEAD", "--out", "x.svg"],
            vec![
                "board",
                "render",
                "main",
                "--compare",
                "HEAD",
                "--out",
                "x.svg",
            ],
            vec!["board", "scene", "main"],
        ] {
            let v = ok(&board, &run, daemon, &args);
            assert_eq!(
                v["schema"],
                ryueda::OUTPUT_SCHEMA,
                "{args:?}: {}",
                v["schema"]
            );
        }
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// `board render --frame` fits the board at every revision named and the
/// one drawn (ryupdm 9.A): a before and an after whose outline moved are
/// drawn in one window, the union of the two they would have alone.
#[test]
fn board_renders_frame_together() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = board_in_git(&top, &run, daemon);
        // The outline grows from 30 mm to 40 mm wide in the working files.
        let file = board.join("boards/main/board.json");
        let was = std::fs::read_to_string(&file).unwrap();
        let wider = was.replace("30000000", "40000000");
        assert_ne!(
            was, wider,
            "the outline's 30 mm isn't written as 30000000: {was}"
        );
        std::fs::write(&file, wider).unwrap();
        let window = |args: &[&str]| -> Vec<i64> {
            let v = ok(&board, &run, daemon, args);
            v["window"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_i64().unwrap())
                .collect()
        };
        let head = window(&["board", "render", "main", "--out", "h.svg"]);
        let base = window(&["board", "render", "main", "--rev", "HEAD", "--out", "b.svg"]);
        assert_ne!(head, base, "the outline moved");
        let union = vec![
            head[0].min(base[0]),
            head[1].min(base[1]),
            head[2].max(base[2]),
            head[3].max(base[3]),
        ];
        for format in ["svg", "png"] {
            let (h, b) = (format!("h.{format}"), format!("b.{format}"));
            assert_eq!(
                window(&["board", "render", "main", "--frame", "HEAD", "--out", &h]),
                union
            );
            assert_eq!(
                window(&[
                    "board",
                    "render",
                    "main",
                    "--compare",
                    "HEAD",
                    "--frame",
                    "HEAD",
                    "--out",
                    &h
                ]),
                union
            );
            assert_eq!(
                window(&[
                    "board", "render", "main", "--rev", "HEAD", "--frame", "working", "--out", &b
                ]),
                union
            );
        }
        // A revision without the board adds nothing; --window and --frame
        // aren't asked together.
        assert_eq!(
            window(&[
                "board", "render", "main", "--frame", "HEAD~1", "--out", "h.svg"
            ]),
            head
        );
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &[
                "board",
                "render",
                "main",
                "--frame",
                "HEAD",
                "--window",
                "0,0,10,10",
                "--out",
                "h.svg",
            ],
        );
        assert_ne!(code, 0, "{v}");
        assert_eq!(v["error"]["code"], "invalid_param", "{v}");
        assert_eq!(v["error"]["details"]["param"], "frame", "{v}");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// Outside any project, `board render --frame` is a project's command:
/// the service's probe for the board hooks (a ryueda without them
/// answers `usage`).
#[test]
fn the_board_hooks_probe_answers_outside_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let at = dir.path().join("p");
    std::fs::create_dir_all(&at).unwrap();
    let (code, v) = ryueda(
        &at,
        &run,
        false,
        &["board", "render", "x", "--frame", "HEAD", "--out", "x.svg"],
    );
    assert_ne!(code, 0, "{v}");
    assert_eq!(v["error"]["code"], "project_not_found", "{v}");
}

/// `board scene --planes none` is the scene without its polygons (ryupdm
/// 9.A): what the service's picker reads.
#[test]
fn a_scene_without_planes_names_owners_and_boxes() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = board_in_git(&top, &run, daemon);
        for args in [
            vec!["board", "scene", "main", "--planes", "none"],
            vec![
                "board", "scene", "main", "--planes", "none", "--rev", "HEAD",
            ],
        ] {
            let v = ok(&board, &run, daemon, &args);
            assert_eq!(v["schema"], ryueda::OUTPUT_SCHEMA, "{args:?}");
            let owners = v["owners"].as_array().unwrap();
            assert!(owners.iter().any(|o| o["ref"] == "main:R1/1"), "{owners:?}");
            for o in owners {
                assert!(o["bbox"].as_array().is_some_and(|b| b.len() == 4), "{o}");
                assert!(
                    o["layers"]
                        .as_array()
                        .is_some_and(|l| l.iter().all(Value::is_string)),
                    "{o}"
                );
            }
        }
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &["board", "scene", "main", "--planes", "some"],
        );
        assert_ne!(code, 0, "{v}");
        assert_eq!(v["error"]["code"], "usage", "{v}");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// `diff --drc` names the layers a board's change shows on (ryupdm 9.A):
/// the layers of what the compare marks and ghosts. Without `--drc` the
/// boards aren't built, and it says nothing.
#[test]
fn diff_names_the_layers_a_board_change_shows_on() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = board_in_git(&top, &run, daemon);
        ok(
            &board,
            &run,
            daemon,
            &["board", "place", "main", "R1", "--at", "12,10"],
        );
        let v = ok(&board, &run, daemon, &["diff", "--boards", "--drc"]);
        let b = &v["boards"][0];
        assert_eq!(b["board"], "main", "{b}");
        let layers: Vec<&str> = b["layers"]
            .as_array()
            .unwrap_or_else(|| panic!("no layers: {b}"))
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect();
        assert!(layers.contains(&"copper.top"), "{layers:?}");
        assert!(
            !layers.contains(&"outline"),
            "the outline didn't move: {layers:?}"
        );
        let mut sorted = layers.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(layers, sorted, "sorted by name, each once");
        // Every layer named is one the compare scene marks or ghosts.
        let scene = ok(
            &board,
            &run,
            daemon,
            &["board", "scene", "main", "--compare", "HEAD"],
        );
        let mut seen = std::collections::BTreeSet::new();
        for o in scene["owners"].as_array().unwrap() {
            if scene["marks"].get(o["ref"].as_str().unwrap()).is_some() {
                seen.extend(o["layers"].as_object().unwrap().keys().cloned());
            }
        }
        for g in scene["ghosts"].as_array().unwrap() {
            seen.extend(g["layers"].as_object().unwrap().keys().cloned());
        }
        assert_eq!(
            layers,
            seen.iter().map(String::as_str).collect::<Vec<_>>(),
            "diff and the compare scene agree"
        );
        // A board that didn't change shows on no layer; without --drc
        // nothing is said.
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-qm", "moved"]);
        let same = ok(&board, &run, daemon, &["diff", "--boards", "--drc"]);
        assert_eq!(same["boards"][0]["layers"], json!([]), "{}", same["boards"]);
        let plain = ok(
            &board,
            &run,
            daemon,
            &["diff", "--boards", "--from", "HEAD~1", "--to", "HEAD"],
        );
        assert!(
            plain["boards"][0].get("layers").is_none(),
            "{}",
            plain["boards"]
        );
        let against = ok(
            &board,
            &run,
            daemon,
            &[
                "diff", "--boards", "--drc", "--from", "HEAD~1", "--to", "HEAD",
            ],
        );
        assert_eq!(against["boards"][0]["layers"], json!(layers));
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// `resolve` answers board anchors beside design anchors, at the working
/// files and at a revision (ryupdm 9.A).
#[test]
fn resolve_stands_board_anchors() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = board_in_git(&top, &run, daemon);
        let v = ok(
            &board,
            &run,
            daemon,
            &[
                "resolve",
                "board/main:R1",
                "board/main:R1/1",
                "board/main:via/none",
                "board/other:R1",
            ],
        );
        assert_eq!(v["schema"], ryueda::OUTPUT_SCHEMA);
        let r = v["refs"].as_array().unwrap();
        assert_eq!(
            (&r[0]["stands"], &r[0]["kind"]),
            (&json!(true), &json!("part")),
            "{}",
            r[0]
        );
        assert_eq!(
            (&r[1]["stands"], &r[1]["kind"]),
            (&json!(true), &json!("pad")),
            "{}",
            r[1]
        );
        assert_eq!(r[1]["board"], "main");
        assert!(
            r[1]["box"][1][0].as_i64() > r[1]["box"][0][0].as_i64(),
            "{}",
            r[1]
        );
        assert_eq!(r[2]["gone"], true, "{}", r[2]);
        assert_eq!(r[3]["removed_in"], "board", "{}", r[3]);
        // Before the board was committed there was none.
        let then = ok(
            &board,
            &run,
            daemon,
            &["resolve", "board/main:R1", "--rev", "HEAD~1"],
        );
        assert_eq!(then["refs"][0]["removed_in"], "board", "{then}");
        // The scene's box is the anchor's.
        let scene = ok(
            &board,
            &run,
            daemon,
            &["board", "scene", "main", "--planes", "none"],
        );
        let pad = scene["owners"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["ref"] == "main:R1/1")
            .unwrap();
        let b = &pad["bbox"];
        assert_eq!(r[1]["box"], json!([[b[0], b[1]], [b[2], b[3]]]));
        let (code, bad) = ryueda(&board, &run, daemon, &["resolve", "board/main"]);
        assert_ne!(code, 0, "{bad}");
        assert_eq!(bad["error"]["details"]["param"], "ref", "{bad}");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}
