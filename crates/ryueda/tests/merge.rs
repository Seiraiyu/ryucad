//! ryueda's merges through Git itself (design 518): the driver merging
//! by value, `merge status` and `merge resolve` both ways (in process and
//! through the daemon), the shared hook refusing an unsettled commit,
//! layouts merged at status time, and the steps Git merges in (merge,
//! rebase, cherry-pick).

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

/// The items of `merge status` (which says its schema, design 667).
fn items(dir: &Path, run: &Path, daemon: bool) -> Vec<Value> {
    let v = ok(dir, run, daemon, &["merge", "status"]);
    assert_eq!(v["schema"], json!(ryueda::OUTPUT_SCHEMA), "{v}");
    assert_eq!(
        v["schema"], 3,
        "check answers its report (ryueda 22.F): {v}"
    );
    v["conflicts"].as_array().cloned().unwrap_or_default()
}

/// Commits everything in `top`.
fn commit_all(top: &Path, message: &str) {
    git(top, &["add", "-A"]);
    git(top, &["commit", "-q", "-m", message]);
}

/// The breakout laid out and committed on `main`, then a branch `theirs`
/// adding C97 on SCL and changing R1's value, and `main` adding C98 on
/// SCL: both sides' new capacitors take the same free space.
fn laid_out_branches(top: &Path, run: &Path) -> std::path::PathBuf {
    let board = breakout_in_git(top, run);
    ok(&board, run, false, &["layout"]);
    commit_all(top, "laid out");
    git(top, &["checkout", "-q", "-b", "theirs"]);
    for args in [
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            "c_100n",
            "--id",
            "c97",
            "--refdes",
            "C97",
        ],
        vec!["connect", "breakout/c97/1", "SCL"],
        vec!["component", "edit", "breakout/r1", "--value", "47k"],
    ] {
        ok(&board, run, false, &args);
    }
    commit_all(top, "theirs");
    git(top, &["checkout", "-q", "main"]);
    for args in [
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            "c_100n",
            "--id",
            "c98",
            "--refdes",
            "C98",
        ],
        vec!["connect", "breakout/c98/1", "SCL"],
    ] {
        ok(&board, run, false, &args);
    }
    commit_all(top, "ours");
    board
}

#[test]
fn layouts_merge_at_status_time_and_relayout_settles_them() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = laid_out_branches(&top, &run);
        let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
        assert!(!merged, "both sides changed the layout");
        // The connectivity merged by value: each side's files, R1 theirs.
        let r1: Value = serde_json::from_slice(
            &std::fs::read(board.join("blocks/breakout/components/r1.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(r1["value"], "47k", "{r1}");
        let list = items(&board, &run, daemon);
        let whole = ok(&board, &run, daemon, &["merge", "status"]);
        assert!(
            whole["already_failing"]["by_code"].is_array() && whole["warnings"].is_array(),
            "{whole}"
        );
        let areas: Vec<&Value> = list
            .iter()
            .filter(|c| c["kind"] == "layout_conflict")
            .collect();
        assert!(!areas.is_empty(), "{list:?}");
        assert_eq!(areas[0]["id"], "breakout#area:1");
        assert_eq!(areas[0]["repairs"][0]["id"], "relayout");
        // The whole file beside the areas (#995).
        let whole_item = list
            .iter()
            .find(|c| c["kind"] == "layout_whole")
            .unwrap_or_else(|| panic!("{list:?}"));
        assert_eq!(whole_item["id"], "breakout#layout");
        assert_eq!(whole_item["choices"], json!(["ours", "theirs"]));
        assert_eq!(whole_item["with"], areas[0]["with"]);
        let refs = areas
            .iter()
            .flat_map(|a| a["concerns"]["refs"].as_array().unwrap().clone())
            .collect::<Vec<_>>();
        assert!(
            refs.contains(&json!("breakout/c97")) && refs.contains(&json!("breakout/c98")),
            "{refs:?}"
        );
        // Staged with its record, the shared hook refuses the commit.
        git(&top, &["add", "-A"]);
        let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
        assert!(!committed);
        assert!(said.contains("breakout#area:1"), "{said}");
        // One area alone is refused when the block has more.
        let ids: Vec<String> = areas[0]["with"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_owned())
            .collect();
        if ids.len() > 1 {
            let (code, v) = ryueda(
                &board,
                &run,
                daemon,
                &["merge", "resolve", &ids[0], "--repair", "relayout"],
            );
            assert_eq!(
                (code, v["error"]["code"].clone()),
                (1, json!("invalid_param")),
                "{v}"
            );
        }
        let mut args = vec!["merge", "resolve"];
        args.extend(ids.iter().map(String::as_str));
        args.extend(["--repair", "relayout"]);
        let v = ok(&board, &run, daemon, &args);
        assert_eq!(
            v["changes"],
            json!([{"path": "blocks/breakout/layout.json", "change": "written"}])
        );
        assert_eq!(v["status"]["clean"], true, "{v}");
        if daemon {
            // One logged change: undo brings the record back, and redo settles it.
            ok(&board, &run, true, &["undo"]);
            assert!(
                items(&board, &run, true)
                    .iter()
                    .any(|c| c["kind"] == "layout_conflict")
            );
            ok(&board, &run, true, &["redo"]);
            assert_eq!(ok(&board, &run, true, &["merge", "status"])["clean"], true);
        }
        commit_all(&top, "merged");
        // What was committed is current: laying out again changes nothing.
        ok(&board, &run, daemon, &["layout"]);
        let out = git_command(&top)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert!(
            out.stdout.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        if daemon {
            ok(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// #858: both sides add the same capacitor and each says where it goes
/// (`near` on one, `beside … above` on the other). Its area settles by
/// either side, and by laying it out again, each on its own copy of the
/// merge: none is refused as an instruction conflict.
#[test]
fn an_area_whose_sides_place_one_part_apart_settles_every_way() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    ok(&board, &run, false, &["layout"]);
    commit_all(&top, "laid out");
    let add = |board: &Path| {
        for args in [
            vec![
                "component",
                "add",
                "breakout",
                "--of",
                "c_100n",
                "--id",
                "c99",
                "--refdes",
                "C99",
            ],
            vec!["connect", "breakout/c99/1", "SCL"],
        ] {
            ok(board, &run, false, &args);
        }
    };
    git(&top, &["checkout", "-q", "-b", "theirs"]);
    add(&board);
    ok(
        &board,
        &run,
        false,
        &["place", "breakout", "beside C99 R2 above"],
    );
    commit_all(&top, "theirs");
    git(&top, &["checkout", "-q", "main"]);
    add(&board);
    ok(&board, &run, false, &["place", "breakout", "near C99 R1.1"]);
    commit_all(&top, "ours");
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
    assert!(!merged, "both sides changed the layout");
    for repair in [&["--ours"][..], &["--theirs"], &["--repair", "relayout"]] {
        let copy = dir.path().join(format!("copy{}", repair.join("")));
        let status = std::process::Command::new("cp")
            .args(["-a"])
            .arg(&top)
            .arg(&copy)
            .status()
            .unwrap();
        assert!(status.success());
        let board = copy.join(board.strip_prefix(&top).unwrap());
        let run = dir.path().join(format!("run{}", repair.join("")));
        let areas: Vec<String> = items(&board, &run, false)
            .iter()
            .filter(|c| c["kind"] == "layout_conflict")
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect();
        assert!(!areas.is_empty(), "{repair:?}: C99 placed apart");
        let mut args = vec!["merge", "resolve"];
        args.extend(areas.iter().map(String::as_str));
        args.extend(repair.iter().copied());
        let (code, v) = ryueda(&board, &run, false, &args);
        assert_eq!(code, 0, "{repair:?}: {v}");
    }
}

/// The breakout committed on `main`, then `theirs` setting R1 to 47k and
/// tagging it, and `main` setting it to 10k and adding a net: R1's value
/// is the one conflict.
fn value_branches(top: &Path, run: &Path) -> std::path::PathBuf {
    let board = breakout_in_git(top, run);
    git(top, &["checkout", "-q", "-b", "theirs"]);
    ok(
        &board,
        run,
        false,
        &["component", "edit", "breakout/r1", "--value", "47k"],
    );
    ok(
        &board,
        run,
        false,
        &["tag", "R1", "--block", "breakout", "--add", "critical"],
    );
    commit_all(top, "theirs");
    git(top, &["checkout", "-q", "main"]);
    ok(
        &board,
        run,
        false,
        &["component", "edit", "breakout/r1", "--value", "10k"],
    );
    ok(
        &board,
        run,
        false,
        &["net", "add", "breakout", "INT", "--id", "int"],
    );
    commit_all(top, "ours");
    board
}

const R1: &str = "blocks/breakout/components/r1.json";

#[test]
fn a_value_conflict_is_recorded_listed_refused_and_settled() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = value_branches(&top, &run);
        let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
        assert!(!merged);
        // The driver merged R1 by value: theirs' tag in, the value recorded.
        let v: Value = serde_json::from_slice(&std::fs::read(board.join(R1)).unwrap()).unwrap();
        assert_eq!(v["tags"], json!(["critical"]));
        assert_eq!(v["value"], "10k", "ours' in place");
        assert_eq!(v["conflicts"]["/value"]["theirs"], "47k");
        assert!(
            board.join("blocks/breakout/nets/int.json").is_file(),
            "ours' net"
        );
        let list = items(&board, &run, daemon);
        assert_eq!(list.len(), 1, "{list:?}");
        let id = format!("{R1}#/value");
        assert_eq!(list[0]["id"], id.as_str());
        assert_eq!(
            list[0]["concerns"],
            json!({"block": "breakout", "refs": ["breakout/r1"]})
        );
        // Loading the file fails until it is settled; check says so.
        let (code, c) = ryueda(&board, &run, daemon, &["check"]);
        assert_eq!(code, 1, "{c}");
        // Staged with its record, the hook refuses the commit.
        git(&top, &["add", "-A"]);
        let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
        assert!(!committed && said.contains(&id), "{said}");
        // Settled by theirs; unstaged until added; then committed.
        let r = ok(&board, &run, daemon, &["merge", "resolve", &id, "--theirs"]);
        assert_eq!(r["status"]["clean"], true);
        assert_eq!(r["status"]["unstaged"], json!([R1]));
        let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
        assert!(
            !committed && said.contains("differ from what would be committed"),
            "{said}"
        );
        commit_all(&top, "merge");
        let v: Value = serde_json::from_slice(&std::fs::read(board.join(R1)).unwrap()).unwrap();
        assert_eq!(
            (v["value"].clone(), v["format"].clone()),
            (json!("47k"), json!(2))
        );
        assert_eq!(
            ryueda(&board, &run, daemon, &["merge", "status"]).1["error"]["code"],
            "not_merging"
        );
        if daemon {
            ok(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// #1103: during a value conflict the conflicted component is drawn, at
/// the value its file holds (ours), marked unsettled; check, the netlist
/// and ERC still refuse the file.
#[test]
fn a_conflicted_component_is_drawn_unsettled_and_still_refused() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = value_branches(&top, &run);
        let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
        assert!(!merged);
        let sc = ok(&board, &run, daemon, &["scene", "--block", "breakout"]);
        let owners = sc["owners"].as_array().unwrap();
        let r1: Vec<&Value> = owners
            .iter()
            .filter(|o| o["ref"] == "breakout/r1")
            .collect();
        assert_eq!(r1.len(), 1, "R1 drawn: {owners:?}");
        assert_eq!(r1[0]["unsettled"], true, "{:?}", r1[0]);
        assert!(
            owners
                .iter()
                .filter(|o| o["ref"] != "breakout/r1")
                .all(|o| o.get("unsettled").is_none()),
            "only R1 is unsettled"
        );
        assert!(sc.to_string().contains("10k"), "ours' value drawn");
        let (code, c) = ryueda(&board, &run, daemon, &["check"]);
        assert_eq!(code, 1, "{c}");
        assert!(c.to_string().contains("merge_conflict"), "{c}");
        let (code, n) = ryueda(&board, &run, daemon, &["netlist"]);
        assert_ne!(code, 0, "the netlist is refused: {n}");
        if daemon {
            ok(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn rebase_and_cherry_pick_stop_on_a_record_and_go_on_once_settled() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = value_branches(&top, &run);
    let id = format!("{R1}#/value");
    // Rebase theirs onto main: its commit stops on R1.
    git(&top, &["checkout", "-q", "theirs"]);
    let (rebased, _) = git_try(&top, &[], &["rebase", "-q", "main"]);
    assert!(!rebased);
    let st = ok(&board, &run, false, &["merge", "status"]);
    assert_eq!(st["step"], "rebase");
    ok(&board, &run, false, &["merge", "resolve", &id, "--ours"]);
    git(&top, &["add", "-A"]);
    let (done, said) = git_try(&top, &["core.editor=true"], &["rebase", "--continue"]);
    assert!(done, "{said}");
    // Cherry-pick main's commit onto a branch from the base.
    git(&top, &["checkout", "-q", "-b", "pick", "HEAD~2"]);
    ok(
        &board,
        &run,
        false,
        &["component", "edit", "breakout/r1", "--value", "22k"],
    );
    commit_all(&top, "pick base");
    let (picked, _) = git_try(&top, &[], &["cherry-pick", "main"]);
    assert!(!picked);
    assert_eq!(
        ok(&board, &run, false, &["merge", "status"])["step"],
        "cherry-pick"
    );
    ok(
        &board,
        &run,
        false,
        &["merge", "resolve", &id, "--value", "33k"],
    );
    git(&top, &["add", "-A"]);
    let (done, said) = git_try(&top, &["core.editor=true"], &["cherry-pick", "--continue"]);
    assert!(done, "{said}");
    let v: Value = serde_json::from_slice(&std::fs::read(board.join(R1)).unwrap()).unwrap();
    assert_eq!(v["value"], "33k");
}

#[test]
fn crlf_checkouts_merge_by_value_too() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    git(&top, &["checkout", "-q", "-b", "theirs"]);
    ok(
        &board,
        &run,
        false,
        &["component", "edit", "breakout/r1", "--value", "47k"],
    );
    commit_all(&top, "theirs");
    git(&top, &["checkout", "-q", "main"]);
    ok(
        &board,
        &run,
        false,
        &["component", "edit", "breakout/r1", "--refdes", "R9"],
    );
    commit_all(&top, "ours");
    // Git for Windows' default: the attributes' eol=lf keeps files LF.
    let (merged, said) = git_try(
        &top,
        &["core.autocrlf=true"],
        &["merge", "-q", "theirs", "-m", "m"],
    );
    assert!(merged, "{said}");
    let text = std::fs::read_to_string(board.join(R1)).unwrap();
    assert!(!text.contains('\r'), "{text:?}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (v["value"].clone(), v["refdes"].clone()),
        (json!("47k"), json!("R9"))
    );
}

#[cfg(unix)]
#[test]
fn ryucads_hook_line_and_ryuedas_share_the_hook() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    // A stand-in ryucad that notes each run and passes.
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let ryucad = bin.join("ryucad");
    ryu_doc::testing::write_program(
        &ryucad,
        "#!/bin/sh\necho ran >> \"$(dirname \"$0\")/ran\"\nexit 0\n",
    );
    git(&top, &["init", "-q"]);
    // ryucad's hook as it wrote it before the shared one (ryu-git takes it in).
    let hooks = top.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for name in ["pre-merge-commit", "pre-commit"] {
        let p = hooks.join(name);
        ryu_doc::testing::write_program(
            &p,
            &format!(
                "#!/bin/sh\n# ryucad: refuse a merge commit while a ryucad project's merge is unresolved (`ryucad git install`)\nexec '{}' merge status --hook\n",
                ryucad.display()
            ),
        );
    }
    std::fs::create_dir_all(top.join("board")).unwrap();
    ok(&top.join("board"), &run, false, &["init"]);
    let hook = std::fs::read_to_string(hooks.join("pre-commit")).unwrap();
    assert!(
        hook.contains("# ryucad") && hook.contains("# ryueda"),
        "{hook}"
    );
    // `init` writes no erc.json: the base has one, so both sides change it
    // (added on both, it would be one id_collision for the whole file).
    std::fs::write(
        top.join("board/erc.json"),
        "{\n  \"format\": 1,\n  \"kind\": \"ryueda.erc\",\n  \"severity\": {\n    \"pin_conflict\": \"warning\"\n  }\n}\n",
    )
    .unwrap();
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "init"]);
    assert!(bin.join("ran").is_file(), "ryucad's line ran");
    // A ryueda record left staged: ryueda's line refuses, after ryucad's ran.
    git(&top, &["checkout", "-q", "-b", "theirs"]);
    std::fs::write(top.join("board/erc.json"), "{\n  \"format\": 1,\n  \"kind\": \"ryueda.erc\",\n  \"severity\": {\n    \"pin_conflict\": \"off\"\n  }\n}\n").unwrap();
    commit_all(&top, "theirs");
    git(&top, &["checkout", "-q", "main"]);
    std::fs::write(top.join("board/erc.json"), "{\n  \"format\": 1,\n  \"kind\": \"ryueda.erc\",\n  \"severity\": {\n    \"pin_conflict\": \"error\"\n  }\n}\n").unwrap();
    commit_all(&top, "ours");
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
    assert!(!merged);
    git(&top, &["add", "-A"]);
    let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
    assert!(
        !committed && said.contains("erc.json#/severity/pin_conflict"),
        "{said}"
    );
}

#[test]
fn a_merge_is_told_to_watchers() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = value_branches(&top, &run);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
    assert!(!merged);
    let out = ryueda_cmd(
        &board,
        &run,
        true,
        &[
            "--as",
            "watcher",
            "watch",
            "--topic",
            "merge",
            "--timeout",
            "20",
        ],
    )
    .output()
    .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let note = &v["result"]["notifications"][0];
    assert_eq!(note["method"], "merge.changed", "{v}");
    assert_eq!(note["params"]["merging"], true);
    assert_eq!(
        note["params"]["status"]["conflicts"][0]["id"],
        format!("{R1}#/value")
    );
    ok(&board, &run, true, &["daemon", "stop"]);
}

/// Runs each command in `board`, which must succeed.
fn script(board: &Path, run: &Path, cmds: &[Vec<&str>]) {
    for args in cmds {
        ok(board, run, false, args);
    }
}

/// The breakout committed with a spare library component R 10k, then
/// branch `theirs` and `main` (ours) each running their commands, and
/// `git merge --no-commit theirs` begun (`--no-commit`, so the hook never
/// decides whether the merge stops).
fn branches(
    top: &Path,
    run: &Path,
    ours: &[Vec<&str>],
    theirs: &[Vec<&str>],
) -> std::path::PathBuf {
    let board = breakout_in_git(top, run);
    script(
        &board,
        run,
        &[vec![
            "libcomp",
            "create",
            "R 10k",
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--value",
            "10k",
            "--footprint",
            "r_0402",
            "--mpn",
            "BASE",
        ]],
    );
    commit_all(top, "a spare part");
    git(top, &["checkout", "-q", "-b", "theirs"]);
    script(&board, run, theirs);
    commit_all(top, "theirs");
    git(top, &["checkout", "-q", "main"]);
    script(&board, run, ours);
    commit_all(top, "ours");
    let _ = git_try(top, &[], &["merge", "--no-commit", "-q", "theirs"]);
    board
}

/// Settles every item by its first repair (a block's areas together),
/// until the status is clean or an item has none; answers the kinds met,
/// in the order met.
fn settle_all(board: &Path, run: &Path, daemon: bool) -> Vec<String> {
    let mut met = Vec::new();
    for _ in 0..8 {
        let list = items(board, run, daemon);
        let Some(c) = list
            .iter()
            .find(|c| c["repairs"].as_array().is_some_and(|r| !r.is_empty()))
        else {
            assert!(list.is_empty(), "items with no repair left: {list:?}");
            return met;
        };
        met.push(c["kind"].as_str().unwrap().to_owned());
        let repair = c["repairs"][0]["id"].as_str().unwrap();
        let ids: Vec<String> = match c["with"].as_array() {
            Some(all) => all.iter().map(|x| x.as_str().unwrap().to_owned()).collect(),
            None => vec![c["id"].as_str().unwrap().to_owned()],
        };
        let mut args = vec!["merge", "resolve"];
        args.extend(ids.iter().map(String::as_str));
        args.extend(["--repair", repair]);
        ok(board, run, daemon, &args);
    }
    panic!(
        "not settled in eight rounds: {:?}",
        items(board, run, daemon)
    );
}

#[test]
fn designators_names_and_joined_nets_settle_by_their_first_repairs() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let ours = [
            vec![
                "component",
                "add",
                "breakout",
                "--of",
                "r_10k",
                "--id",
                "r8",
                "--refdes",
                "R5",
            ],
            vec!["connect", "breakout/r8/1", "rail:3V3"],
            vec!["connect", "breakout/r8/2", "rail:GND"],
            vec!["net", "add", "breakout", "AUX", "--id", "aux_o"],
            vec!["net", "join", "breakout/SDA", "SCL"],
        ];
        let theirs = [
            vec![
                "component",
                "add",
                "breakout",
                "--of",
                "r_10k",
                "--id",
                "r9",
                "--refdes",
                "R5",
            ],
            vec!["net", "add", "breakout", "AUX", "--id", "aux_t"],
            vec!["connect", "breakout/r9/1", "AUX"],
            vec!["connect", "breakout/r9/2", "SDA"],
        ];
        let board = branches(&top, &run, &ours, &theirs);
        let list = items(&board, &run, daemon);
        let kinds: std::collections::BTreeSet<&str> =
            list.iter().filter_map(|c| c["kind"].as_str()).collect();
        for k in ["refdes_clash", "name_clash", "delete_edit"] {
            assert!(kinds.contains(k), "{k}: {list:?}");
        }
        // Staged as they are, the shared hook refuses the commit.
        git(&top, &["add", "-A"]);
        let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
        assert!(!committed && said.contains("refdes:board/R5"), "{said}");
        // Through the daemon, one resolution undone and done again.
        if daemon {
            let c = list.iter().find(|c| c["kind"] == "refdes_clash").unwrap();
            ok(
                &board,
                &run,
                true,
                &[
                    "merge",
                    "resolve",
                    c["id"].as_str().unwrap(),
                    "--repair",
                    "renumber",
                ],
            );
            assert!(
                items(&board, &run, true)
                    .iter()
                    .all(|x| x["kind"] != "refdes_clash")
            );
            ok(&board, &run, true, &["undo"]);
            assert!(
                items(&board, &run, true)
                    .iter()
                    .any(|x| x["kind"] == "refdes_clash")
            );
        }
        settle_all(&board, &run, daemon);
        // Ours' R5 stands, theirs' R9 took another; theirs' AUX joined
        // ours'; R9's pin on SDA followed SDA into SCL.
        let read = |p: &str| -> Value {
            serde_json::from_slice(&std::fs::read(board.join(p)).unwrap()).unwrap()
        };
        let r8 = read("blocks/breakout/components/r8.json");
        let r9 = read("blocks/breakout/components/r9.json");
        assert_eq!(r8["refdes"], "R5");
        assert_ne!(r9["refdes"], "R5");
        assert_eq!(
            (r9["pins"]["1"].clone(), r9["pins"]["2"].clone()),
            (json!("aux_o"), json!("scl")),
            "{r9}"
        );
        assert!(!board.join("blocks/breakout/nets/aux_t.json").exists());
        // The repaired merge commits.
        git(&top, &["add", "-A"]);
        let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
        assert!(committed, "{said}");
        if daemon {
            let _ = ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn a_library_component_both_sides_made_is_renumbered_with_its_users() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let make = |mpn: &'static str| {
        vec![
            "libcomp",
            "create",
            "R 22k",
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--value",
            "22k",
            "--footprint",
            "r_0402",
            "--mpn",
            mpn,
        ]
    };
    let board = branches(
        &top,
        &run,
        &[make("OURS")],
        &[
            make("THEIRS"),
            vec![
                "component",
                "add",
                "breakout",
                "--of",
                "r_22k",
                "--id",
                "r7",
                "--refdes",
                "R7",
            ],
        ],
    );
    let list = items(&board, &run, false);
    let c = list
        .iter()
        .find(|c| c["id"] == "library/components/r_22k.json#")
        .unwrap_or_else(|| panic!("the collision: {list:?}"));
    assert_eq!(c["kind"], "id_collision");
    assert_eq!(c["repairs"][0]["to"], "r_22k-2");
    ok(
        &board,
        &run,
        false,
        &[
            "merge",
            "resolve",
            "library/components/r_22k.json#",
            "--repair",
            "renumber",
        ],
    );
    let read = |p: &str| -> Value {
        serde_json::from_slice(&std::fs::read(board.join(p)).unwrap()).unwrap()
    };
    assert_eq!(read("library/components/r_22k.json")["mpn"], "OURS");
    assert_eq!(read("library/components/r_22k-2.json")["mpn"], "THEIRS");
    assert_eq!(
        read("blocks/breakout/components/r7.json")["of"],
        json!({"id": "r_22k-2"})
    );
}

/// Each side makes the same part under its own ID (ryueda 23.F, #1616):
/// ours `tp`, theirs `tp_ss`, equal but for theirs' datasheet, each used
/// by a component. `merge status` lists one `same_part` warning (the
/// merge isn't blocked by it), and `keep_ours` leaves `tp` alone, both
/// components naming it.
#[test]
fn two_new_library_components_of_one_part_are_a_same_part_item() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let make = |id: &'static str| {
        vec![
            "libcomp",
            "create",
            "TP",
            "--id",
            id,
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--value",
            "22k",
            "--footprint",
            "r_0402",
            "--mpn",
            "TP22K",
        ]
    };
    let using = |of: &'static str, id: &'static str, refdes: &'static str| {
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            of,
            "--id",
            id,
            "--refdes",
            refdes,
        ]
    };
    let board = branches(
        &top,
        &run,
        &[make("tp"), using("tp", "r7", "R7")],
        &[make("tp_ss"), using("tp_ss", "r8", "R8")],
    );
    let v = ok(&board, &run, false, &["merge", "status"]);
    let same: Vec<&Value> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["kind"] == "same_part")
        .collect();
    assert_eq!(same.len(), 1, "{v}");
    assert_eq!(v["clean"], true, "a warning never blocks: {v}");
    let id = same[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(same[0]["repairs"][0]["id"], "keep_ours", "{v}");
    ok(
        &board,
        &run,
        false,
        &["merge", "resolve", &id, "--repair", "keep_ours"],
    );
    let read = |p: &str| -> Value {
        serde_json::from_slice(&std::fs::read(board.join(p)).unwrap()).unwrap()
    };
    assert!(board.join("library/components/tp.json").exists());
    assert!(!board.join("library/components/tp_ss.json").exists());
    for c in ["r7", "r8"] {
        assert_eq!(
            read(&format!("blocks/breakout/components/{c}.json"))["of"],
            json!({"id": "tp"}),
            "{c}"
        );
    }
    let after = ok(&board, &run, false, &["merge", "status"]);
    assert_eq!(after["clean"], true, "{after}");
    assert!(
        after["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["kind"] != "same_part"),
        "{after}"
    );
    ok(&board, &run, false, &["check"]);
}

/// Both branches draw a symbol `vreg` and make a library component `vreg`
/// of it, so the symbol and the component collide together: once both
/// are renumbered, theirs' component names theirs' symbol, whether one
/// `merge resolve` renumbers both or the symbol's comes first. (The
/// component's alone first is refused: its users would name a symbol
/// whose record is still unsettled.)
#[test]
fn a_symbol_and_its_library_component_renumbered_together_stay_wired() {
    let make = |pins: &'static str, mpn: &'static str| {
        vec![
            vec![
                "symbol",
                "create",
                "vreg",
                "--template",
                "ic",
                "--pins",
                pins,
            ],
            vec![
                "libcomp",
                "create",
                "VREG",
                "--symbol",
                "vreg",
                "--prefix",
                "U",
                "--value",
                "vreg",
                "--footprint",
                "r_0402",
                "--mpn",
                mpn,
            ],
        ]
    };
    let sym = "library/symbols/vreg.json#";
    let comp = "library/components/vreg.json#";
    for batches in [vec![vec![sym, comp]], vec![vec![sym], vec![comp]]] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = branches(
            &top,
            &run,
            &make(
                r#"[{"number":"1","name":"A","type":"passive"},{"number":"2","name":"B","type":"passive"}]"#,
                "OURS",
            ),
            &make(
                r#"[{"number":"1","name":"IN","type":"passive"},{"number":"2","name":"OUT","type":"passive"}]"#,
                "THEIRS",
            ),
        );
        let list = items(&board, &run, false);
        for id in [sym, comp] {
            let c = list
                .iter()
                .find(|c| c["id"] == id)
                .unwrap_or_else(|| panic!("{id}: {list:?}"));
            assert_eq!(c["kind"], "id_collision");
            assert_eq!(c["repairs"][0]["to"], "vreg-2");
        }
        for batch in &batches {
            let mut args = vec!["merge", "resolve"];
            args.extend(batch.iter().copied());
            args.extend(["--repair", "renumber"]);
            ok(&board, &run, false, &args);
        }
        let read = |p: &str| -> Value {
            serde_json::from_slice(&std::fs::read(board.join(p)).unwrap()).unwrap()
        };
        let (ours, theirs) = (
            read("library/components/vreg.json"),
            read("library/components/vreg-2.json"),
        );
        assert_eq!(
            (&ours["mpn"], &ours["symbol"]),
            (&json!("OURS"), &json!({"id": "vreg"})),
            "{batches:?}"
        );
        assert_eq!(
            (&theirs["mpn"], &theirs["symbol"]),
            (&json!("THEIRS"), &json!({"id": "vreg-2"})),
            "{batches:?}"
        );
        assert_ne!(
            read("library/symbols/vreg.json"),
            read("library/symbols/vreg-2.json")
        );
    }
}

#[test]
fn a_library_component_deleted_under_a_placement_is_restored() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = branches(
        &top,
        &run,
        &[vec!["libcomp", "delete", "r_10k"]],
        &[vec![
            "component",
            "add",
            "breakout",
            "--of",
            "r_10k",
            "--id",
            "r9",
            "--refdes",
            "R9",
        ]],
    );
    let list = items(&board, &run, false);
    let c = list
        .iter()
        .find(|c| c["kind"] == "delete_edit")
        .unwrap_or_else(|| panic!("the deleted libcomp: {list:?}"));
    assert_eq!(c["id"], "blocks/breakout/components/r9.json#/of");
    assert_eq!(c["repairs"][0]["id"], "restore");
    ok(
        &board,
        &run,
        false,
        &[
            "merge",
            "resolve",
            c["id"].as_str().unwrap(),
            "--repair",
            "restore",
        ],
    );
    assert!(board.join("library/components/r_10k.json").exists());
}

#[test]
fn what_the_merge_broke_blocks_the_commit_until_fixed() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    // A class in the base; theirs deletes it, ours gives SDA it.
    let board = breakout_in_git(&top, &run);
    script(
        &board,
        &run,
        &[vec!["class", "add", "Fast", "--id", "fast"]],
    );
    commit_all(&top, "a class");
    git(&top, &["checkout", "-q", "-b", "theirs"]);
    script(&board, &run, &[vec!["class", "delete", "fast"]]);
    commit_all(&top, "theirs");
    git(&top, &["checkout", "-q", "main"]);
    script(
        &board,
        &run,
        &[vec!["net", "edit", "breakout/SDA", "--class", "Fast"]],
    );
    commit_all(&top, "ours");
    let _ = git_try(&top, &[], &["merge", "--no-commit", "-q", "theirs"]);
    let list = items(&board, &run, false);
    let c = list
        .iter()
        .find(|c| c["kind"] == "merge_faults")
        .unwrap_or_else(|| panic!("what the merge broke: {list:?}"));
    assert_eq!(c["id"], "faults:blocks/breakout/nets/sda.json#/class");
    assert_eq!(c["cause"], "both");
    // #1615: an item that offers nothing says so, and how it settles.
    let id = c["id"].as_str().unwrap().to_owned();
    let (code, v) = ryueda(&board, &run, false, &["merge", "resolve", &id, "--ours"]);
    assert_ne!(code, 0, "{v}");
    let msg = v["error"]["message"].as_str().unwrap();
    assert!(msg.contains("offers no choice or repair"), "{msg}");
    assert!(!msg.ends_with("it takes "), "{msg}");
    git(&top, &["add", "-A"]);
    let (committed, _) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
    assert!(!committed);
    // Fixed by an edit: the class taken off SDA.
    ok(
        &board,
        &run,
        false,
        &["net", "edit", "breakout/SDA", "--class", ""],
    );
    assert!(items(&board, &run, false).is_empty());
    git(&top, &["add", "-A"]);
    let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
    assert!(committed, "{said}");
}

/// The breakout with board `main` (30 x 20 mm), every part placed and
/// `base` run, all committed, then branch `theirs` and `main` (ours)
/// each running their commands, and `git merge --no-commit theirs` begun
/// (plan 14.C).
fn board_branches(
    top: &Path,
    run: &Path,
    base: &[Vec<&str>],
    ours: &[Vec<&str>],
    theirs: &[Vec<&str>],
) -> std::path::PathBuf {
    let board = breakout_in_git(top, run);
    script(
        &board,
        run,
        &[
            vec![
                "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
            ],
            vec![
                "board",
                "place",
                "main",
                "--ops",
                r#"[{"ref":"R1","at":["5mm","5mm"]},{"ref":"R2","at":["10mm","5mm"]},{"ref":"C2","at":["15mm","5mm"]},{"ref":"C3","at":["20mm","5mm"]},{"ref":"J1","at":["25mm","10mm"]},{"ref":"U2","at":["10mm","12mm"]},{"ref":"C1","at":["5mm","15mm"]},{"ref":"U1","at":["20mm","15mm"]}]"#,
            ],
        ],
    );
    script(&board, run, base);
    commit_all(top, "board");
    git(top, &["checkout", "-q", "-b", "theirs"]);
    script(&board, run, theirs);
    commit_all(top, "theirs");
    git(top, &["checkout", "-q", "main"]);
    script(&board, run, ours);
    commit_all(top, "ours");
    let _ = git_try(top, &[], &["merge", "--no-commit", "-q", "theirs"]);
    board
}

/// #2159: a part both sides moved: its item names the part by its
/// designator and its board, as a DRC finding would, and a track's its
/// track.
#[test]
fn a_placements_conflict_names_its_part_and_board() {
    let dir = tempfile::tempdir().unwrap();
    let (top, run) = (dir.path().join("repo"), dir.path().join("run"));
    std::fs::create_dir_all(&top).unwrap();
    let t = track("sda", "tsda", "2");
    let board = board_branches(
        &top,
        &run,
        &[vec!["board", "track", "add", "main", "--ops", &t]],
        &[
            vec![
                "board",
                "place",
                "main",
                "R1",
                "--at",
                "4.8,5",
                "--allow-errors",
            ],
            vec![
                "board", "track", "edit", "main", "tsda", "--width", "0.25mm",
            ],
        ],
        &[
            vec![
                "board",
                "place",
                "main",
                "R1",
                "--at",
                "5.2,5",
                "--allow-errors",
            ],
            vec!["board", "track", "edit", "main", "tsda", "--width", "0.3mm"],
        ],
    );
    let v = ok(&board, &run, false, &["merge", "status"]);
    let mut seen = std::collections::BTreeMap::new();
    for c in v["conflicts"].as_array().unwrap() {
        assert_eq!(c["concerns"]["board"], "main", "{c}");
        seen.insert(
            c["pointer"].as_str().unwrap().to_owned(),
            c["concerns"]["refs"].clone(),
        );
    }
    assert_eq!(seen.get("/at"), Some(&json!(["main:R1"])), "{v}");
    assert_eq!(
        seen.get("/width_nm"),
        Some(&json!(["main:track/tsda"])),
        "{v}"
    );
}

/// A track's `--ops` across the board at height `y` mm, 0.2 mm wide:
/// theirs' `tscl` at 2 mm and ours' `tsda` at 2.25 mm are 0.05 mm apart.
fn track(net: &str, id: &str, y: &str) -> String {
    format!(
        r#"[{{"net":"{net}","layer":"top","width":"0.2mm","path":[["2mm","{y}mm"],["28mm","{y}mm"]],"id":"{id}"}}]"#
    )
}

#[test]
fn two_branches_tracks_too_close_are_a_board_clash() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let (o, t) = (track("sda", "tsda", "2.25"), track("scl", "tscl", "2"));
    let board = board_branches(
        &top,
        &run,
        &[],
        &[vec!["board", "track", "add", "main", "--ops", &o]],
        &[vec!["board", "track", "add", "main", "--ops", &t]],
    );
    let v = ok(&board, &run, false, &["merge", "status"]);
    assert_eq!(v["clean"], false, "{v}");
    let list = v["conflicts"].as_array().unwrap();
    let c = list
        .iter()
        .find(|c| c["kind"] == "board_clash")
        .unwrap_or_else(|| panic!("a board clash: {v}"));
    assert_eq!(c["finding"]["code"], "drc_clearance", "{c}");
    assert_eq!(c["id"], "board:main/71fe55cf69247988");
    assert_eq!(c["cause"], "both");
    assert_eq!(c["concerns"]["board"], "main");
    assert_eq!(
        c["concerns"]["refs"],
        json!(["main:track/tscl", "main:track/tsda"])
    );
    assert_eq!(
        c["files"],
        json!([
            "boards/main/tracks/tscl.json",
            "boards/main/tracks/tsda.json"
        ])
    );
    assert_eq!(
        c["objects"],
        json!([
            {"file": "boards/main/tracks/tscl.json", "side": "theirs"},
            {"file": "boards/main/tracks/tsda.json", "side": "ours"}
        ])
    );
    let ids: Vec<&str> = c["repairs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["keep_ours", "keep_theirs"],
        "one file each: ours' kept first"
    );
    for r in c["repairs"].as_array().unwrap() {
        assert_eq!(r["leaves"], json!([]), "each repair settles it: {r}");
    }
    // A stale revision is refused: the board's guards a board item.
    let info = ok(&board, &run, false, &["info"]);
    let rev = info["boards"]["main"]
        .as_str()
        .expect("the board's revision")
        .to_owned();
    let (code, refused) = ryueda(
        &board,
        &run,
        false,
        &[
            "merge",
            "resolve",
            c["id"].as_str().unwrap(),
            "--repair",
            "keep_ours",
            "--expect",
            "0000",
        ],
    );
    assert_eq!(code, 1, "{refused}");
    assert_eq!(refused["error"]["code"], "conflict");
    assert_eq!(
        refused["error"]["details"]["actual"],
        rev.as_str(),
        "guarded by the board's revision"
    );
    // The breakout's open nets are on both sides: listed, not blocking.
    assert!(
        v["already_failing"]["by_code"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["code"] == "net_open"),
        "{v}"
    );
}

/// DRC lists 1,000 findings of a code (#1358). A merge is judged by all of
/// them: an old error the sides' lists leave out isn't new in the merge,
/// and a new one the merge's own list leaves out still is.
#[test]
fn a_merge_is_judged_past_drcs_cap() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    // A row of holes under the least drill and too near each other, off the
    // board: an error for each, and for each two neighbours.
    let hole = |id: &str, x: i64, y: i64| json!({"at": [x, y], "drill": "0.3", "id": id});
    let row: Vec<Value> = (0..1_031)
        .map(|i| hole(&format!("h{i:04}"), -5_000_000 - i * 400_000, 0))
        .collect();
    let file = dir.path().join("row.json");
    std::fs::write(&file, json!(row).to_string()).unwrap();
    let row = format!("@{}", file.display());
    let one = |id: &str, x: i64| json!([hole(id, x, 5_000_000)]).to_string();
    let (z1, z2) = (one("z1", -5_000_000), one("z2", -5_400_000));
    let names =
        |from: i64| -> Vec<String> { (from..from + 15).map(|i| format!("h{i:04}")).collect() };
    let (first, second) = (names(0), names(15));
    let delete = |l: &[String]| -> Vec<String> {
        ["board", "hole", "delete", "main"]
            .iter()
            .map(|x| (*x).to_owned())
            .chain(l.iter().cloned())
            .collect()
    };
    let (d1, d2) = (delete(&first), delete(&second));
    let board = board_branches(
        &top,
        &run,
        &[vec![
            "board",
            "hole",
            "add",
            "main",
            "--ops",
            &row,
            "--allow-errors",
            "--brief",
        ]],
        &[
            d1.iter().map(String::as_str).collect(),
            vec![
                "board",
                "hole",
                "add",
                "main",
                "--ops",
                &z1,
                "--allow-errors",
                "--brief",
            ],
        ],
        &[
            d2.iter().map(String::as_str).collect(),
            vec![
                "board",
                "hole",
                "add",
                "main",
                "--ops",
                &z2,
                "--allow-errors",
                "--brief",
            ],
        ],
    );
    let v = ok(&board, &run, false, &["merge", "status"]);
    let found: Vec<(&str, &str)> = (v["conflicts"].as_array().unwrap().iter())
        .map(|c| {
            (
                c["kind"].as_str().unwrap(),
                c["finding"]["code"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(found, [("board_clash", "drc_hole_spacing")], "{v}");
    assert_eq!(
        v["conflicts"][0]["concerns"]["refs"],
        json!(["main:hole/z1", "main:hole/z2"])
    );
}

/// Theirs adds two SCL tracks either side of ours' SDA track: two clashes,
/// and keeping ours in one leaves the other (plan 14.C).
#[test]
fn a_repair_says_what_it_would_leave() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let o = track("sda", "tsda", "2.25");
    let (t, t2) = (track("scl", "tscl", "2"), track("scl", "tscl2", "2.5"));
    let board = board_branches(
        &top,
        &run,
        &[],
        &[vec!["board", "track", "add", "main", "--ops", &o]],
        &[
            vec!["board", "track", "add", "main", "--ops", &t],
            vec!["board", "track", "add", "main", "--ops", &t2],
        ],
    );
    let list = items(&board, &run, false);
    let clashes: Vec<&Value> = list.iter().filter(|c| c["kind"] == "board_clash").collect();
    assert_eq!(clashes.len(), 2, "tsda against each scl track: {list:?}");
    for c in &clashes {
        let repair = |id: &str| {
            c["repairs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .cloned()
                .unwrap()
        };
        // One scl track taken back leaves the other's clash.
        let keep_ours = repair("keep_ours");
        assert_eq!(
            keep_ours["leaves"].as_array().unwrap().len(),
            1,
            "{keep_ours}"
        );
        assert_eq!(keep_ours["leaves"][0]["code"], "drc_clearance");
        assert_eq!(repair("keep_theirs")["leaves"], json!([]));
    }
}

/// A merged board that doesn't check, though each side's did, is listed
/// and blocks (plan 14.C): here its design named as one the project
/// hasn't got, by hand, after a clean merge.
#[test]
fn a_merged_board_that_doesnt_check_is_listed() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = board_branches(
        &top,
        &run,
        &[],
        &[vec!["board", "place", "main", "C1", "--at", "5,16"]],
        &[vec!["board", "place", "main", "R1", "--at", "5,6"]],
    );
    let path = board.join("boards/main/board.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["design"] = json!("nope");
    std::fs::write(&path, ryueda::canonical::to_string(&v)).unwrap();
    let list = items(&board, &run, false);
    let c = list
        .iter()
        .find(|c| c["kind"] == "board_unchecked")
        .unwrap_or_else(|| panic!("{list:?}"));
    assert_eq!(c["id"], "board:main#unchecked");
    assert_eq!(c["concerns"]["board"], "main");
    assert_eq!(c["files"], json!(["boards/main/board.json"]));
    assert_eq!(c["repairs"], json!([]));
}

/// Theirs deletes net SPARE; ours runs a track on it: a `delete_edit`
/// with `restore` and `remove` (plan 14.C), not a fault blamed on ours.
#[test]
fn a_track_on_a_net_the_other_side_removed_restores_or_goes() {
    for (daemon, repair) in [(false, "restore"), (true, "remove")] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let o = track("spare", "tspare", "18");
        let board = board_branches(
            &top,
            &run,
            &[vec!["net", "add", "breakout", "SPARE", "--id", "spare"]],
            &[vec!["board", "track", "add", "main", "--ops", &o]],
            &[vec!["net", "delete", "breakout/spare"]],
        );
        let list = items(&board, &run, daemon);
        let c = list
            .iter()
            .find(|c| c["kind"] == "delete_edit")
            .unwrap_or_else(|| panic!("{list:?}"));
        assert_eq!(c["id"], "boards/main/tracks/tspare.json#/net");
        assert_eq!(
            (c["removed_by"].clone(), c["edited_by"].clone()),
            (json!("theirs"), json!("ours"))
        );
        assert_eq!(c["concerns"]["board"], "main");
        let ids: Vec<&str> = c["repairs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["restore", "remove"]);
        assert!(
            !list.iter().any(|c| c["kind"] == "merge_faults"),
            "covered: {list:?}"
        );
        ok(
            &board,
            &run,
            daemon,
            &[
                "merge",
                "resolve",
                c["id"].as_str().unwrap(),
                "--repair",
                repair,
            ],
        );
        match repair {
            "restore" => assert!(board.join("blocks/breakout/nets/spare.json").exists()),
            _ => assert!(!board.join("boards/main/tracks/tspare.json").exists()),
        }
        let after = items(&board, &run, daemon);
        assert!(
            after.iter().all(|c| c["kind"] != "delete_edit"),
            "{after:?}"
        );
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// A board clash settled by either repair, in process and through the
/// daemon; the answer says what it did to the board's DRC, and undo
/// brings the clash back (plan 14.C).
#[test]
fn a_board_clash_settles_by_either_repair_and_says_what_it_did_to_drc() {
    for (daemon, repair, gone) in [(false, "keep_ours", "tscl"), (true, "keep_theirs", "tsda")] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let (o, t) = (track("sda", "tsda", "2.25"), track("scl", "tscl", "2"));
        let board = board_branches(
            &top,
            &run,
            &[],
            &[vec!["board", "track", "add", "main", "--ops", &o]],
            &[vec!["board", "track", "add", "main", "--ops", &t]],
        );
        let list = items(&board, &run, daemon);
        let c = list.iter().find(|c| c["kind"] == "board_clash").unwrap();
        let fid = c["finding"]["id"].as_str().unwrap().to_owned();
        let v = ok(
            &board,
            &run,
            daemon,
            &[
                "merge",
                "resolve",
                c["id"].as_str().unwrap(),
                "--repair",
                repair,
            ],
        );
        assert!(
            !board
                .join(format!("boards/main/tracks/{gone}.json"))
                .exists()
        );
        // The clash, and the deleted track's own copper_dangling and its
        // two copper_antenna ends (16.D): the test's tracks reach no pad
        // (#1388).
        let removed = v["boards"]["main"]["removed"].as_array().unwrap();
        assert!(removed.contains(&json!(fid)), "{v}");
        assert_eq!(removed.len(), 4, "{v}");
        assert!(items(&board, &run, daemon).is_empty());
        if daemon {
            // Undone through the daemon: the clash is back.
            ok(&board, &run, true, &["undo"]);
            assert!(
                items(&board, &run, true)
                    .iter()
                    .any(|c| c["kind"] == "board_clash")
            );
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// #1359 (ryueda 15.A): `merge resolve --dry-run` answers what the
/// repair would do to the board's DRC and the status after, and writes
/// nothing: the clash is still listed, both ways.
#[test]
fn merge_resolve_previews_its_boards_drc() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let (o, t) = (track("sda", "tsda", "2.25"), track("scl", "tscl", "2"));
        let board = board_branches(
            &top,
            &run,
            &[],
            &[vec!["board", "track", "add", "main", "--ops", &o]],
            &[vec!["board", "track", "add", "main", "--ops", &t]],
        );
        let list = items(&board, &run, daemon);
        let c = list.iter().find(|c| c["kind"] == "board_clash").unwrap();
        let fid = c["finding"]["id"].as_str().unwrap().to_owned();
        let v = ok(
            &board,
            &run,
            daemon,
            &[
                "merge",
                "resolve",
                c["id"].as_str().unwrap(),
                "--repair",
                "keep_ours",
                "--dry-run",
            ],
        );
        assert_eq!(v["dry_run"], json!(true), "{v}");
        let removed = v["boards"]["main"]["removed"].as_array().unwrap();
        assert!(removed.contains(&json!(fid)), "{v}");
        let b = &v["checks"]["boards"][0];
        assert_eq!(b["board"], json!("board/main"), "{v}");
        assert!(
            b["drc"]["removed"]
                .as_array()
                .unwrap()
                .contains(&json!(fid)),
            "{v}"
        );
        // Nothing written: the track is there and the clash still listed.
        assert!(board.join("boards/main/tracks/tscl.json").exists());
        assert!(
            items(&board, &run, daemon)
                .iter()
                .any(|c| c["kind"] == "board_clash")
        );
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// The hook refuses the merge commit while a board clash is listed, and
/// lets it through once settled; the same with the sides swapped (plan
/// 14.C).
#[test]
fn the_hook_holds_a_board_clash_back_until_settled() {
    for swap in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let (o, t) = (track("sda", "tsda", "2.25"), track("scl", "tscl", "2"));
        let (ours, theirs) = if swap { (&t, &o) } else { (&o, &t) };
        let board = board_branches(
            &top,
            &run,
            &[],
            &[vec!["board", "track", "add", "main", "--ops", ours]],
            &[vec!["board", "track", "add", "main", "--ops", theirs]],
        );
        git(&top, &["add", "-A"]);
        let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
        assert!(!committed, "the hook holds it back");
        assert!(said.contains("board_clash"), "{said}");
        let c = items(&board, &run, false)
            .into_iter()
            .find(|c| c["kind"] == "board_clash")
            .unwrap();
        let first = c["repairs"][0]["id"].as_str().unwrap().to_owned();
        ok(
            &board,
            &run,
            false,
            &[
                "merge",
                "resolve",
                c["id"].as_str().unwrap(),
                "--repair",
                &first,
            ],
        );
        git(&top, &["add", "-A"]);
        let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
        assert!(committed, "{said}");
    }
}

/// Ours moves R2 onto theirs' new SCL track: a clash of a placement and a
/// track, whose keep_ours takes the track back (plan 14.C).
#[test]
fn a_part_moved_under_the_other_sides_track_clashes() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let t = track("scl", "tscl", "2");
    let board = board_branches(
        &top,
        &run,
        &[],
        &[vec!["board", "place", "main", "R2", "--at", "10,2"]],
        &[vec!["board", "track", "add", "main", "--ops", &t]],
    );
    let list = items(&board, &run, false);
    let c = list
        .iter()
        .find(|c| {
            c["kind"] == "board_clash"
                && c["files"]
                    == json!([
                        "boards/main/placements/r2.json",
                        "boards/main/tracks/tscl.json"
                    ])
        })
        .unwrap_or_else(|| panic!("{list:?}"));
    let keep = c["repairs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "keep_ours")
        .unwrap();
    assert_eq!(
        keep["writes"],
        json!([{"path": "boards/main/tracks/tscl.json", "change": "removed"}])
    );
}

/// Theirs unplaces R2 and deletes it from the design; ours moves R2. Git
/// stops on the placement (modify/delete); kept as ours, the placement is
/// an orphan neither side had, settled by unplace (plan 14.C).
#[test]
fn a_placement_kept_for_a_deleted_part_is_unplaced() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = board_branches(
        &top,
        &run,
        &[],
        &[vec!["board", "place", "main", "R2", "--at", "11,5"]],
        &[
            vec!["board", "unplace", "main", "R2"],
            vec!["component", "delete", "breakout/r2"],
        ],
    );
    let list = items(&board, &run, false);
    let md = list
        .iter()
        .find(|c| c["kind"] == "modify_delete")
        .unwrap_or_else(|| panic!("{list:?}"));
    ok(
        &board,
        &run,
        false,
        &["merge", "resolve", md["id"].as_str().unwrap(), "--ours"],
    );
    // Settled files wait for `git add`; staged, the merge is judged.
    git(&top, &["add", "-A"]);
    let list = items(&board, &run, false);
    let c = list
        .iter()
        .find(|c| c["kind"] == "board_clash" && c["finding"]["code"] == "board_placement_orphan")
        .unwrap_or_else(|| panic!("{list:?}"));
    assert_eq!(c["repairs"][0]["id"], "unplace");
    ok(
        &board,
        &run,
        false,
        &[
            "merge",
            "resolve",
            c["id"].as_str().unwrap(),
            "--repair",
            "unplace",
        ],
    );
    assert!(!board.join("boards/main/placements/r2.json").exists());
    let after = items(&board, &run, false);
    assert!(
        after.iter().all(|c| c["kind"] != "board_clash"),
        "{after:?}"
    );
}

#[test]
fn a_blocks_whole_layout_settles_its_areas_and_places_the_rest() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = laid_out_branches(&top, &run);
        let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
        assert!(!merged);
        let list = items(&board, &run, daemon);
        let areas: Vec<String> = list
            .iter()
            .filter(|c| c["kind"] == "layout_conflict")
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect();
        assert!(!areas.is_empty(), "{list:?}");
        // With an area in the same batch: one or the other.
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &["merge", "resolve", "breakout#layout", &areas[0], "--ours"],
        );
        assert_eq!(code, 1, "{v}");
        assert_eq!(v["error"]["code"], "invalid_param", "{v}");
        // Alone: ours' file, theirs' C97 placed, every area settled.
        let out = ok(
            &board,
            &run,
            daemon,
            &["merge", "resolve", "breakout#layout", "--ours"],
        );
        assert_eq!(out["replaced"], json!(areas), "{out}");
        let after = items(&board, &run, daemon);
        assert!(
            after
                .iter()
                .all(|c| !c["kind"].as_str().unwrap().starts_with("layout")),
            "{after:?}"
        );
        let layout: Value = serde_json::from_slice(
            &std::fs::read(board.join("blocks/breakout/layout.json")).unwrap(),
        )
        .unwrap();
        assert!(layout["placed"].get("c97").is_some(), "{layout}");
        assert!(layout["placed"].get("c98").is_some(), "{layout}");
    }
}

/// Both sides add component `tp4` (theirs as `theirs_refdes` on SCL,
/// ours as C98 on SDA), place it, and add net `spare` (SPARE1 theirs,
/// SPARE2 ours); theirs routes a track on its `spare`.
fn collided_branches(top: &Path, run: &Path, theirs_refdes: &str) -> std::path::PathBuf {
    collided_on(top, run, theirs_refdes, ["SDA", "SCL"])
}

/// [`collided_branches`] with `tp4`'s pin 1 on nets `on` (ours',
/// theirs'), which may name each side's own `spare`.
fn collided_on(top: &Path, run: &Path, theirs_refdes: &str, on: [&str; 2]) -> std::path::PathBuf {
    let spare_track = r#"[{"net":"spare","layer":"top","width":"0.2mm","path":[["2mm","18mm"],["6mm","18mm"]],"id":"tspare"}]"#;
    let side = |refdes: &str, net: &str, name: &str, x: &str| -> Vec<Vec<String>> {
        let place = format!(r#"[{{"ref":"{refdes}","at":["{x}","10mm"]}}]"#);
        [
            vec![
                "component",
                "add",
                "breakout",
                "--of",
                "c_100n",
                "--id",
                "tp4",
                "--refdes",
                refdes,
            ],
            vec!["net", "add", "breakout", name, "--id", "spare"],
            vec!["connect", "breakout/tp4/1", net],
            vec!["board", "place", "main", "--ops", &place],
        ]
        .iter()
        .map(|a| a.iter().map(|s| s.to_string()).collect())
        .collect()
    };
    let ours = side("C98", on[0], "SPARE2", "5mm");
    let mut theirs = side(theirs_refdes, on[1], "SPARE1", "15mm");
    theirs.push(
        ["board", "track", "add", "main", "--ops", spare_track]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    );
    fn borrow(v: &[Vec<String>]) -> Vec<Vec<&str>> {
        v.iter()
            .map(|a| a.iter().map(String::as_str).collect())
            .collect()
    }
    board_branches(top, run, &[], &borrow(&ours), &borrow(&theirs))
}

#[test]
fn both_sides_kept_through_git_and_what_follows() {
    for (daemon, theirs_refdes, kept_refdes) in [(false, "C97", "C97"), (true, "C98", "C4")] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = collided_branches(&top, &run, theirs_refdes);
        let v = ok(&board, &run, daemon, &["merge", "status"]);
        // What is still to judge (#1360) and what the sides differ in (#1361).
        assert_eq!(v["pending"][0]["until"], "records", "{v}");
        let c = v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "blocks/breakout/components/tp4.json#")
            .unwrap_or_else(|| panic!("{v}"))
            .clone();
        assert!(
            c["differs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["at"] == "/pins/1"),
            "{c}"
        );
        assert_eq!(c["with"].as_array().unwrap().len(), 2, "{c}");
        // Both sides kept, the placement with it (#860).
        let out = ok(
            &board,
            &run,
            daemon,
            &[
                "merge",
                "resolve",
                "blocks/breakout/components/tp4.json#",
                "blocks/breakout/nets/spare.json#",
                "--repair",
                "keep_both",
            ],
        );
        assert_eq!(out["resolved"].as_array().unwrap().len(), 3, "{out}");
        for p in [
            "blocks/breakout/components/tp4-2.json",
            "blocks/breakout/nets/spare-2.json",
            "boards/main/placements/tp4-2.json",
        ] {
            assert!(board.join(p).exists(), "{p}");
        }
        let read = |p: &str| -> Value {
            serde_json::from_slice(&std::fs::read(board.join(p)).unwrap()).unwrap()
        };
        assert_eq!(
            read("blocks/breakout/components/tp4-2.json")["refdes"],
            kept_refdes
        );
        // Theirs' track follows its net's new ID.
        assert_eq!(read("boards/main/tracks/tspare.json")["net"], "spare-2");
        let after = ok(&board, &run, daemon, &["merge", "status"]);
        // Every record settled: the semantic judgement ran. (A part
        // renumbered here names its board findings by its new
        // designator, so a side's open it shares can list as a clash.)
        assert!(
            after["pending"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["until"] != "records"),
            "{after}"
        );
        assert!(
            after["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["kind"] != "id_collision" && c["kind"] != "refdes_clash"),
            "{after}"
        );
    }
}

#[test]
fn a_kept_part_on_a_kept_net_follows_it_in_either_order() {
    // Both sides' tp4 on their own `spare`, kept both in either order.
    let comp = "blocks/breakout/components/tp4.json#";
    let net = "blocks/breakout/nets/spare.json#";
    for (daemon, first, second) in [(false, comp, net), (true, net, comp)] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = collided_on(&top, &run, "C97", ["SPARE2", "SPARE1"]);
        let read = |p: &str| -> Value {
            serde_json::from_slice(&std::fs::read(board.join(p)).unwrap()).unwrap()
        };
        let out = ok(
            &board,
            &run,
            daemon,
            &["merge", "resolve", first, second, "--repair", "keep_both"],
        );
        assert_eq!(out["resolved"].as_array().unwrap().len(), 3, "{out}");
        assert_eq!(
            read("blocks/breakout/components/tp4.json")["pins"]["1"],
            "spare",
            "ours' part on ours' net"
        );
        assert_eq!(
            read("blocks/breakout/components/tp4-2.json")["pins"]["1"],
            "spare-2",
            "theirs' part on theirs' net, {first} first"
        );
        assert_eq!(read("boards/main/tracks/tspare.json")["net"], "spare-2");
        let after = ok(&board, &run, daemon, &["merge", "status"]);
        assert!(
            after["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["kind"] != "id_collision"),
            "{after}"
        );
    }
}

/// Pads `refs` of board `main` of the breakout as `board_branches`
/// places it: their centres, in nm.
fn pads_at(refs: [&str; 2]) -> [(i64, i64); 2] {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    // Each side must commit something: a via each, far from the pads.
    let board = board_branches(
        &top,
        &run,
        &[],
        &[vec![
            "board", "via", "add", "main", "--net", "rail:gnd", "--at", "1,1", "--id", "va",
        ]],
        &[vec![
            "board", "via", "add", "main", "--net", "rail:gnd", "--at", "29,1", "--id", "vb",
        ]],
    );
    let v = ok(&board, &run, false, &["board", "show", "main", "--pads"]);
    refs.map(|r| {
        let p = v["pads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["reference"] == r)
            .unwrap_or_else(|| panic!("{r}: {v}"));
        (p["at"][0].as_i64().unwrap(), p["at"][1].as_i64().unwrap())
    })
}

#[test]
fn both_sides_routing_one_connection_is_flagged_and_dropped() {
    // R2/1 (9.52, 5 mm) to J1/3 (25, 8.73 mm), both on scl: ours down
    // then across at J1/3's height, theirs 1 mm lower.
    let [a, b] = pads_at(["main:R2/1", "main:J1/3"]);
    let route = |id: &str, y: i64| {
        format!(
            r#"[{{"net":"scl","layer":"top","width":"0.2mm","path":[["{}nm","{}nm"],["{}nm","{}nm"],["{}nm","{}nm"],["{}nm","{}nm"]],"id":"{id}"}}]"#,
            a.0,
            a.1,
            a.0,
            y,
            b.0 - 1_000_000,
            y,
            b.0,
            b.1
        )
    };
    let (ours, theirs) = (route("t_ours", b.1), route("t_theirs", b.1 + 1_000_000));
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = board_branches(
            &top,
            &run,
            &[],
            &[
                vec!["board", "track", "add", "main", "--ops", &ours],
                vec![
                    "board", "via", "add", "main", "--net", "rail:gnd", "--at", "3,18", "--id",
                    "v_ours",
                ],
            ],
            &[
                vec!["board", "track", "add", "main", "--ops", &theirs],
                vec![
                    "board", "via", "add", "main", "--net", "rail:gnd", "--at", "4,18", "--id",
                    "v_theirs",
                ],
            ],
        );
        let v = ok(&board, &run, daemon, &["merge", "status"]);
        let w: Vec<&Value> = v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["kind"] == "board_redundant")
            .collect();
        assert_eq!(w.len(), 2, "a chain pair and a via cluster: {v}");
        let tracks = w
            .iter()
            .find(|w| w["added"]["unit"] == "tracks")
            .unwrap_or_else(|| panic!("{v}"));
        assert_eq!(tracks["repairs"][0]["id"], "drop_theirs", "{tracks}");
        let id = tracks["id"].as_str().unwrap().to_owned();
        let out = ok(
            &board,
            &run,
            daemon,
            &["merge", "resolve", &id, "--repair", "drop_theirs"],
        );
        assert!(
            !board.join("boards/main/tracks/t_theirs.json").exists(),
            "{out}"
        );
        assert!(board.join("boards/main/tracks/t_ours.json").exists());
        let after = ok(&board, &run, daemon, &["merge", "status"]);
        assert!(
            after["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|w| w["id"] != id.as_str()),
            "{after}"
        );
    }
}

#[test]
fn the_same_part_both_sides_placed_is_flagged_and_dropped() {
    let side = |id: &'static str, refdes: &'static str, x: &'static str| -> Vec<Vec<String>> {
        let place = format!(r#"[{{"ref":"{refdes}","at":["{x}","18mm"]}}]"#);
        let pin = |n: &str| format!("breakout/{id}/{n}");
        let owned = |a: &[&str]| -> Vec<String> { a.iter().map(|s| s.to_string()).collect() };
        vec![
            owned(&[
                "component",
                "add",
                "breakout",
                "--of",
                "c_100n",
                "--id",
                id,
                "--refdes",
                refdes,
            ]),
            owned(&["connect", &pin("1"), "SCL"]),
            owned(&["connect", &pin("2"), "rail:GND"]),
            owned(&["board", "place", "main", "--ops", &place]),
        ]
    };
    fn borrow(v: &[Vec<String>]) -> Vec<Vec<&str>> {
        v.iter()
            .map(|a| a.iter().map(String::as_str).collect())
            .collect()
    }
    let (ours, theirs) = (side("cq1", "C97", "12mm"), side("cq2", "C98", "12.4mm"));
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = board_branches(&top, &run, &[], &borrow(&ours), &borrow(&theirs));
        let v = ok(&board, &run, daemon, &["merge", "status"]);
        let dup: Vec<&Value> = v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["kind"] == "component_redundant")
            .collect();
        assert_eq!(dup.len(), 1, "{v}");
        let id = dup[0]["id"].as_str().unwrap().to_owned();
        // The two copies' courtyards clash, and keeping either side's
        // board alone would leave the other part unplaced: withheld.
        for c in v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "board_clash")
        {
            assert!(
                c["repairs"].as_array().unwrap().iter().all(|r| r["leaves"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|l| l["code"] != "board_unplaced")),
                "a repair resolve would refuse is offered: {c}"
            );
        }
        let out = ok(
            &board,
            &run,
            daemon,
            &["merge", "resolve", &id, "--repair", "drop_theirs"],
        );
        for p in [
            "blocks/breakout/components/cq2.json",
            "boards/main/placements/cq2.json",
        ] {
            assert!(!board.join(p).exists(), "{p}: {out}");
        }
        assert!(board.join("blocks/breakout/components/cq1.json").exists());
        let after = ok(&board, &run, daemon, &["merge", "status"]);
        assert_eq!(after["clean"], true, "{after}");
        assert!(
            after["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|w| w["id"] != id.as_str()),
            "{after}"
        );
    }
}
