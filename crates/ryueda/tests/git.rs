//! ryueda in Git, from the CLI: reads at any revision, both ways (in
//! process and through the daemon), `git install`, `init` in a
//! repository, textconv through `git diff`, and doctor.

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/gitrepo.rs"]
mod gitrepo;
use gitrepo::*;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[test]
fn reads_at_any_revision_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        let (_, before) = ryueda(&board, &run, daemon, &["netlist"]);
        // A design file broken in the work tree: HEAD still reads.
        let design = std::fs::read_dir(board.join("designs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::write(&design, "{").unwrap();
        let (code, at) = ryueda(&board, &run, daemon, &["netlist", "--rev", "HEAD"]);
        assert_eq!(code, 0, "{at}");
        assert_eq!(at["result"]["commit"].as_str().unwrap().len(), 40);
        let mut without = at["result"].clone();
        without.as_object_mut().unwrap().remove("commit");
        assert_eq!(without, before["result"]);
        for args in [
            vec!["erc", "--rev", "HEAD"],
            vec!["check", "--rev", "HEAD"],
            vec!["describe", "--rev", "HEAD"],
            vec!["lib", "check", "--rev", "HEAD"],
            vec!["block", "show", "breakout", "--rev", "HEAD"],
        ] {
            let (code, v) = ryueda(&board, &run, daemon, &args);
            // `check` answers its report passing or not (ryueda 22.F).
            assert!(
                code == 0 || v["error"]["code"] == "check_failed" || v["result"]["passed"] == false,
                "{args:?}: {v}"
            );
            if v["ok"] == true {
                assert_eq!(v["result"]["commit"], at["result"]["commit"], "{args:?}");
            }
        }
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &["render", "--rev", "HEAD", "--out", "x.svg"],
        );
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["result"]["commit"], at["result"]["commit"]);
        assert!(board.join("x.svg").is_file());
        assert_eq!(
            ryueda(&board, &run, daemon, &["netlist", "--rev", "nope"]).1["error"]["code"],
            "rev_not_found"
        );
        assert_eq!(
            ryueda(&board, &run, daemon, &["netlist", "--rev", "working"]).0,
            1,
            "working is the broken files"
        );
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// A revision read from Git holds the project's presets and testbenches
/// (12.C, owner question 1): `sim show --rev` reads a committed
/// testbench, a commit's revision is the working one's, and `diff
/// --from` sees both removed.
#[test]
fn presets_and_testbenches_are_in_a_revision_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        let ops = r#"[{"op": "add", "probe": "sda", "net": "sda"}]"#;
        for args in [
            vec!["preset", "create", "acme-2l", "--from", "jlc-2l"],
            vec![
                "sim", "create", "I2C", "--ground", "rail:gnd", "--id", "i2c", "--ops", ops,
            ],
        ] {
            let (code, v) = ryueda(&board, &run, false, &args);
            assert_eq!(code, 0, "{args:?}: {v}");
        }
        git(&top, &["add", "."]);
        git(&top, &["commit", "-q", "-m", "a preset and a testbench"]);
        let (_, working) = ryueda(&board, &run, daemon, &["sim", "list"]);
        let (code, at) = ryueda(&board, &run, daemon, &["sim", "list", "--rev", "HEAD"]);
        assert_eq!(code, 0, "{at}");
        assert_eq!(at["result"]["revision"], working["result"]["revision"]);
        assert_eq!(at["result"]["sims"][0]["id"], "i2c");
        let (code, shown) = ryueda(
            &board,
            &run,
            daemon,
            &["sim", "show", "i2c", "--rev", "HEAD"],
        );
        assert_eq!(code, 0, "{shown}");
        assert_eq!(shown["result"]["bench"]["probes"][0]["net"], "sda");
        std::fs::remove_file(board.join("sims/i2c.json")).unwrap();
        std::fs::remove_file(board.join("presets/acme-2l.json")).unwrap();
        let (code, d) = ryueda(&board, &run, daemon, &["diff", "--from", "HEAD"]);
        assert_eq!(code, 0, "{d}");
        assert_eq!(d["result"]["sims"][0]["status"], "removed", "{d}");
        assert_eq!(d["result"]["presets"][0]["status"], "removed", "{d}");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn outside_a_repository_a_revision_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let board = dir.path().join("board");
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, &run, false, &["init"]);
    let (code, v) = ryueda(&board, &run, false, &["netlist", "--rev", "HEAD"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("not_a_git_repo")));
}

/// A daemon kept across its repository deleted and made again at the same
/// path is replaced, not left answering for the old one (#1288).
#[cfg(unix)]
#[test]
fn a_daemon_across_a_repository_made_again_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    // A repository holding a project at `top/proj`, committed.
    let make = |top: &Path| -> PathBuf {
        let proj = top.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        git(top, &["init", "-q"]);
        assert_eq!(ryueda(&proj, &run, false, &["init"]).0, 0);
        assert_eq!(
            ryueda(
                &proj,
                &run,
                false,
                &["block", "create", "Top", "--id", "top"]
            )
            .0,
            0
        );
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "one"]);
        proj
    };
    let top = dir.path().join("repo");
    let proj = make(&top);
    let (_, v) = ryueda(&proj, &run, true, &["merge", "status"]);
    assert_eq!(v["error"]["code"], "not_merging", "{v}");
    let pid = ryueda(&proj, &run, true, &["daemon", "status"]).1["result"]["pid"].clone();
    // The same path, a new repository: made beside it, then swapped in, so
    // the watcher never sees the project gone.
    make(&dir.path().join("next"));
    std::fs::remove_dir_all(&top).unwrap();
    std::fs::rename(dir.path().join("next"), &top).unwrap();
    let (_, v) = ryueda(&proj, &run, true, &["merge", "status"]);
    assert_eq!(v["error"]["code"], "not_merging", "{v}");
    let (_, s) = ryueda(&proj, &run, true, &["daemon", "status"]);
    assert_ne!(s["result"]["pid"], pid, "a new daemon: {s}");
    ryueda(&proj, &run, true, &["daemon", "stop"]);
}

#[test]
fn init_in_a_repository_sets_the_clone_up_and_install_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(top.join("board")).unwrap();
    git(&top, &["init", "-q"]);
    let (code, v) = ryueda(&top.join("board"), &run, false, &["init"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["git"]["scope"], "local");
    let attrs = std::fs::read_to_string(top.join("board/.gitattributes")).unwrap();
    assert!(
        attrs.contains("designs/*.json merge=ryueda diff=ryueda text eol=lf"),
        "{attrs}"
    );
    let config = std::fs::read_to_string(top.join(".git/config")).unwrap();
    assert!(
        config.contains("' git textconv") && config.contains("renames = false"),
        "{config}"
    );
    assert!(
        config.contains("' git merge-driver %O %A %B %P") && config.contains("[merge \"ryueda\"]"),
        "{config}"
    );
    let hook = std::fs::read_to_string(top.join(".git/hooks/pre-merge-commit")).unwrap();
    assert!(
        hook.contains("# ryueda") && hook.contains("' merge status --hook"),
        "{hook}"
    );
    // Installed again: nothing to write.
    let (code, v) = ryueda(&top.join("board"), &run, false, &["git", "install"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        std::fs::read_to_string(top.join(".git/hooks/pre-merge-commit")).unwrap(),
        hook
    );
    // Outside a merge the hook's check passes at once.
    let out = ryueda_cmd(
        &top.join("board"),
        &run,
        false,
        &["merge", "status", "--hook"],
    )
    .output()
    .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let (code, v) = ryueda(
        &top.join("board"),
        &run,
        false,
        &["git", "install", "--global"],
    );
    assert_eq!((code, &v["result"]["scope"]), (0, &json!("global")), "{v}");
    let global = std::fs::read_to_string(run.with_file_name("gitconfig")).unwrap();
    assert!(
        global.contains("textconv") && !global.contains("renames"),
        "{global}"
    );
    assert!(global.contains("git merge-driver"), "{global}");
}

/// #1447, #1676: `ryueda git install` from a linked worktree with a
/// relative `-C` registers the drivers: the binary is in no checkout of
/// the clone (ryu-git's `drivers::holding`, which ryueda shares).
#[test]
fn git_install_from_a_linked_worktree_with_a_relative_folder() {
    let d = tempfile::tempdir().unwrap();
    let top = d.path();
    let (main, wt) = (top.join("repos/acme/w"), top.join("worktrees/w1"));
    std::fs::create_dir_all(&main).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("HOME", top)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_GLOBAL")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&main, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    std::fs::create_dir(wt.join("eda")).unwrap();
    let out = assert_cmd::Command::cargo_bin("ryueda")
        .unwrap()
        .args(["-C", "eda", "git", "install"])
        .current_dir(&wt)
        .env("HOME", top)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_RUNTIME_DIR", top.join("run"))
        .env("RYUEDA_CONFIG_DIR", top.join("config"))
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["skipped"], Value::Null, "{v}");
    let config = std::fs::read_to_string(main.join(".git/config")).unwrap();
    assert!(config.contains("[merge \"ryueda\"]"), "{config}");
}

#[test]
fn git_diff_reads_values() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    // The installed textconv runs this test's ryueda.
    let exe = assert_cmd::cargo::cargo_bin("ryueda");
    let exe = exe.to_string_lossy().replace('\\', "/");
    git(
        &top,
        &[
            "config",
            "diff.ryueda.textconv",
            &format!("'{exe}' git textconv"),
        ],
    );
    let comp = std::fs::read_dir(board.join("blocks"))
        .unwrap()
        .flat_map(|b| {
            std::fs::read_dir(b.unwrap().path().join("components"))
                .into_iter()
                .flatten()
        })
        .next()
        .unwrap()
        .unwrap()
        .path();
    let text = std::fs::read_to_string(&comp).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    let old = v["value"].as_str().unwrap_or_default().to_owned();
    let mut edited = v.clone();
    edited["value"] = json!("47k");
    std::fs::write(&comp, serde_json::to_string_pretty(&edited).unwrap() + "\n").unwrap();
    let out = git_command(&top)
        .args(["diff", "--no-color", "--", comp.to_str().unwrap()])
        .output()
        .unwrap();
    let diff = String::from_utf8(out.stdout).unwrap();
    assert!(diff.contains("+value = 47k"), "{diff}");
    if !old.is_empty() {
        assert!(diff.contains(&format!("-value = {old}")), "{diff}");
    }
    assert!(!diff.contains('{'), "values, not JSON: {diff}");
    // Printed as Git reads it: plain text, never the JSON envelope.
    let printed = std::process::Command::new(assert_cmd::cargo::cargo_bin("ryueda"))
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["git", "textconv", comp.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(printed.status.success());
    assert!(
        String::from_utf8(printed.stdout)
            .unwrap()
            .starts_with("ryueda.component format ")
    );
}

#[test]
fn doctor_repairs_are_logged_and_undone() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    // A model the library holds and no footprint names, and lost lines.
    std::fs::create_dir_all(board.join("library/models")).unwrap();
    std::fs::write(board.join("library/models/old.step"), "ISO-10303-21;\n").unwrap();
    std::fs::write(board.join(".gitattributes"), "*.png binary\n").unwrap();
    for daemon in [false, true] {
        let (code, v) = ryueda(&board, &run, daemon, &["doctor"]);
        assert_eq!(code, 0, "{v}");
        let codes: Vec<&str> = v["result"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["code"].as_str().unwrap())
            .collect();
        assert!(
            codes.contains(&"gitattributes_missing") && codes.contains(&"model_orphaned"),
            "{v}"
        );
    }
    let (_, v) = ryueda(&board, &run, true, &["doctor"]);
    let ids: Vec<String> = v["result"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "gitattributes_missing" || i["code"] == "model_orphaned")
        .map(|i| i["repairs"][0]["id"].as_str().unwrap().to_owned())
        .collect();
    let mut args = vec!["doctor"];
    for id in &ids {
        args.extend(["--repair", id.as_str()]);
    }
    let (code, v) = ryueda(&board, &run, true, &args);
    assert_eq!(code, 0, "{v}");
    let left: Vec<&Value> = v["result"]["report"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "gitattributes_missing" || i["code"] == "model_orphaned")
        .collect();
    assert!(left.is_empty(), "{v}");
    assert!(!board.join("library/models/old.step").exists());
    // One logged change, undone whole.
    let (code, u) = ryueda(&board, &run, true, &["undo"]);
    assert_eq!(code, 0, "{u}");
    assert!(board.join("library/models/old.step").exists());
    assert_eq!(
        std::fs::read_to_string(board.join(".gitattributes")).unwrap(),
        "*.png binary\n"
    );
    // A stale repair is refused.
    let (code, v) = ryueda(
        &board,
        &run,
        true,
        &["doctor", "--repair", "model_orphaned:remove:x@00000000"],
    );
    assert_eq!((code, &v["error"]["code"]), (1, &json!("repair_conflict")));
    ryueda(&board, &run, true, &["daemon", "stop"]);
}

#[test]
fn check_reports_doctor_and_a_revision_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    std::fs::create_dir_all(board.join("library/models")).unwrap();
    std::fs::write(board.join("library/models/old.step"), "ISO-10303-21;\n").unwrap();
    let (_, v) = ryueda(&board, &run, false, &["check"]);
    let report = &v["result"];
    let doctor: Vec<&str> = report["doctor"]
        .as_array()
        .unwrap_or_else(|| panic!("{v}"))
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert!(doctor.contains(&"model_orphaned"), "{report}");
    assert!(
        !doctor.contains(&"unknown_file"),
        "the loader's faults report those"
    );
    // At a revision there is no folder to doctor.
    let (_, v) = ryueda(&board, &run, false, &["check", "--rev", "HEAD"]);
    let report = &v["result"];
    assert_eq!(report["doctor"], json!([]), "{report}");
}

/// The breakout, laid out and committed, then edited: R1's value, a new
/// R3 on SDA, C3 deleted, SCL renamed and J1 moved.
fn edited_breakout(top: &Path, run: &Path) -> PathBuf {
    let board = breakout_in_git(top, run);
    assert_eq!(ryueda(&board, run, false, &["layout"]).0, 0);
    git(top, &["add", "."]);
    git(top, &["commit", "-q", "-m", "laid out"]);
    for args in [
        vec!["component", "edit", "breakout/r1", "--value", "10k"],
        vec![
            "component",
            "add",
            "breakout",
            "--of",
            "r_4k7",
            "--id",
            "r3",
        ],
        vec!["connect", "breakout/r3/1", "SDA"],
        vec!["connect", "breakout/r3/2", "rail:3V3"],
        vec!["component", "delete", "breakout/c3"],
        vec!["net", "rename", "breakout/scl", "I2C_SCL"],
        vec!["place", "breakout", "--move", "shift J1 right 4"],
    ] {
        let (code, v) = ryueda(&board, run, false, &args);
        assert_eq!(code, 0, "{args:?}: {v}");
    }
    board
}

#[test]
fn diff_says_what_changed_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = edited_breakout(&top, &run);
        let (code, v) = ryueda(&board, &run, daemon, &["diff"]);
        assert_eq!(code, 0, "{v}");
        let r = &v["result"];
        assert_eq!(r["from"]["rev"], "HEAD");
        assert_eq!(r["from"]["commit"].as_str().unwrap().len(), 40);
        assert_eq!(r["to"], json!({"rev": "working", "commit": null}));
        let b = r["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["block"] == "breakout")
            .unwrap();
        let comp = |id: &str| {
            b["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .cloned()
                .unwrap()
        };
        assert_eq!(comp("r1")["status"], "changed");
        assert_eq!(
            (comp("r3")["status"].clone(), comp("r3")["ref"].clone()),
            (json!("added"), json!("breakout/r3"))
        );
        assert_eq!(comp("c3")["status"], "removed");
        let scl = b["nets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "scl")
            .unwrap();
        assert_eq!(scl["name"], "I2C_SCL");
        assert_eq!(b["layout"]["status"], "changed");
        assert!(
            b["layout"]["counts"]["moved"].as_u64().unwrap() >= 1,
            "{}",
            b["layout"]
        );
        assert!(
            b["layout"].get("changes").is_none(),
            "counts only without --layout"
        );
        let (_, l) = ryueda(
            &board,
            &run,
            daemon,
            &["diff", "--layout", "--block", "breakout"],
        );
        let changes = l["result"]["blocks"][0]["layout"]["changes"]
            .as_array()
            .unwrap();
        assert!(
            changes
                .iter()
                .any(|c| c["change"] == "moved" && c["ref"] == "breakout/j1"),
            "{changes:?}"
        );
        let (_, n) = ryueda(&board, &run, daemon, &["diff", "--netlist"]);
        let nets = n["result"]["netlist"][0]["nets"].as_array().unwrap();
        assert!(
            nets.iter().any(|x| x["renamed"]["to"]
                .as_str()
                .is_some_and(|t| t.ends_with("I2C_SCL"))),
            "{nets:?}"
        );
        // Nothing between a revision and itself; a revision it lacks.
        let (_, same) = ryueda(
            &board,
            &run,
            daemon,
            &["diff", "--from", "HEAD", "--to", "HEAD"],
        );
        assert_eq!(same["result"]["blocks"], json!([]));
        assert_eq!(
            ryueda(&board, &run, daemon, &["diff", "--from", "nope"]).1["error"]["code"],
            "rev_not_found"
        );
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn check_against_a_revision_says_what_changed_electrically() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = edited_breakout(&top, &run);
        let (code, v) = ryueda(&board, &run, daemon, &["check", "--against", "HEAD"]);
        let report = v["result"].clone();
        assert_eq!(code == 0, report["passed"] == true, "{v}");
        let a = &report["against"];
        assert_eq!(a["from"]["rev"], "HEAD");
        assert!(
            !a["netlist"][0]["occurrences"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{a}"
        );
        assert_eq!(
            ryueda(
                &board,
                &run,
                daemon,
                &["check", "--rev", "HEAD", "--against", "HEAD~1"]
            )
            .1["error"]["code"],
            "invalid_param"
        );
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// #2740: a library's fetch sends the header the project's own repository
/// is set to send, as a CI checkout's is, and a refusal doesn't repeat it.
#[test]
fn a_librarys_fetch_signs_in_as_the_projects_repository_says() {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (send, heads) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
            let head = lines.map_while(|l| l.ok().filter(|l| !l.is_empty()));
            let _ = send.send(head.collect::<Vec<_>>().join("\n"));
            let _ = stream.write_all(
                b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let board = dir.path().join("repo").join("board");
        std::fs::create_dir_all(&board).unwrap();
        git(&board, &["init", "-q"]);
        let key = format!("http.{base}/.extraHeader");
        git(&board, &["config", &key, "X-Own: s3cret"]);
        assert_eq!(ryueda(&board, &run, daemon, &["init"]).0, 0);
        let url = format!("{base}/lib.git");
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &["lib", "add", "parts", "--url", &url],
        );
        assert_eq!(code, 4, "{v}");
        assert!(!v.to_string().contains("s3cret"), "{v}");
        let head = heads.try_recv().unwrap().to_lowercase();
        assert!(head.contains("x-own: s3cret"), "{head}");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// #2687: while an address is in conflict, its three sides' credentials
/// are in no `git diff` and no answer, whatever form they have; nor when
/// the manifest holds Git's own conflict markers.
#[test]
fn a_conflict_over_an_address_shows_no_sides_credential() {
    // Each side's own credential: a password, a user name, and a token in
    // a query, under a name `check` knows and under one it doesn't.
    let url = |form: usize, side: &str| {
        let s = format!("s3cret-{side}");
        match form {
            0 => format!("ssh://git:{s}@h.invalid/a.git"),
            1 => format!("https://{s}@h.invalid/a.git"),
            2 => format!("https://h.invalid/a.git?token={s}"),
            3 => format!("https://h.invalid/a.git?key={s}"),
            _ => format!("git:{s}@h.invalid:a.git"),
        }
    };
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        let board = top.join("board");
        std::fs::create_dir_all(&board).unwrap();
        git(&top, &["init", "-q", "-b", "main"]);
        assert_eq!(ryueda(&board, &run, daemon, &["init"]).0, 0);
        assert_eq!(ryueda(&board, &run, daemon, &["git", "install"]).0, 0);
        let at = board.join("ryueda.json");
        let write = |side: &str| {
            let mut m: Value = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
            m["format"] = json!(3);
            m["libraries"] = (0..5)
                .map(|i| {
                    let id = format!("{i}").repeat(32);
                    let l = json!({"path": "", "project": id, "url": url(i, side)});
                    (format!("l{i}"), l)
                })
                .collect::<serde_json::Map<_, _>>()
                .into();
            std::fs::write(&at, serde_json::to_string_pretty(&m).unwrap() + "\n").unwrap();
            git(&top, &["add", "-A"]);
            git(&top, &["commit", "-q", "-m", side]);
        };
        write("base");
        git(&top, &["checkout", "-q", "-b", "theirs"]);
        write("theirs");
        git(&top, &["checkout", "-q", "main"]);
        write("ours");
        let (clean, said) = git_try(&top, &[], &["merge", "--no-edit", "theirs"]);
        assert!(!clean, "{said}");
        let kept = std::fs::read_to_string(&at).unwrap();
        for side in ["base", "ours", "theirs"] {
            assert!(
                kept.matches(&format!("s3cret-{side}")).count() >= 5,
                "{kept}"
            );
        }
        let said_by_git = |args: &[&str]| {
            let out = git_command(&top).args(args).output().unwrap();
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        };
        for args in [
            &["diff"][..],
            &["diff", "HEAD"],
            &["diff", "--base"],
            &["diff", "--ours"],
            &["diff", "--theirs"],
            &["log", "-p", "--all"],
        ] {
            let said = said_by_git(args);
            assert!(said.contains("credential hidden"), "{args:?}: {said}");
            assert!(!said.contains("s3cret"), "{args:?}: {said}");
        }
        for args in [
            &["merge", "status"][..],
            &["check"],
            &["doctor"],
            &["diff"],
            &["lib", "list"],
            &["git", "textconv", "ryueda.json"],
        ] {
            let out = ryueda_cmd(&board, &run, daemon, args).output().unwrap();
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(!said.contains("s3cret"), "{args:?}: {said}");
            if args[0] == "merge" {
                assert_eq!(out.status.code(), Some(0), "{said}");
                assert!(said.matches("h.invalid").count() >= 15, "{args:?}: {said}");
            }
        }
        let marked = kept.replacen('{', "{\n<<<<<<< ours", 1);
        std::fs::write(&at, marked).unwrap();
        let said = said_by_git(&["diff"]);
        assert!(
            said.contains("credential hidden") && !said.contains("s3cret"),
            "{said}"
        );
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn an_unfinished_merge_fails_check() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    // A conflict record, as 4.C's driver will leave one.
    let r1 = board.join("blocks/breakout/components/r1.json");
    let mut c: Value = serde_json::from_str(&std::fs::read_to_string(&r1).unwrap()).unwrap();
    c["conflicts"] =
        json!({"/value": {"kind": "value", "base": "4k7", "ours": "10k", "theirs": "2k2"}});
    std::fs::write(&r1, serde_json::to_string_pretty(&c).unwrap() + "\n").unwrap();
    let (code, v) = ryueda(&board, &run, false, &["check"]);
    assert_eq!((code, &v["result"]["passed"]), (1, &json!(false)), "{v}");
    let report = &v["result"];
    assert!(
        report["faults"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "merge_conflict"),
        "{report}"
    );
    let (_, d) = ryueda(&board, &run, false, &["doctor"]);
    assert!(
        d["result"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "merge_conflict"),
        "{d}"
    );
    git(&top, &["checkout", "--", "."]);
    // A path Git left unmerged (a text merge, no driver yet).
    git(&top, &["checkout", "-q", "-b", "theirs"]);
    let (_, _) = ryueda(
        &board,
        &run,
        false,
        &["component", "edit", "breakout/r1", "--value", "2k2"],
    );
    git(&top, &["commit", "-qam", "theirs"]);
    git(&top, &["checkout", "-q", "main"]);
    let (_, _) = ryueda(
        &board,
        &run,
        false,
        &["component", "edit", "breakout/r1", "--value", "10k"],
    );
    git(&top, &["commit", "-qam", "ours"]);
    let out = git_command(&top)
        .args(["merge", "-q", "theirs"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "the merge stops");
    let (code, v) = ryueda(&board, &run, false, &["check"]);
    assert_eq!(code, 1, "{v}");
    let doctor = v["result"]["doctor"].as_array().unwrap();
    assert!(doctor.iter().any(|f| f["code"] == "unmerged_path"), "{v}");
}

#[test]
fn render_compare_paints_what_changed() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = edited_breakout(&top, &run);
        let (code, v) = ryueda(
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
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["result"]["compare"]["rev"], "HEAD");
        assert_eq!(v["result"]["compare"]["commit"].as_str().unwrap().len(), 40);
        let svg = std::fs::read_to_string(board.join("c.svg")).unwrap();
        for want in [
            "data-ref=\"breakout/r3\"",
            "data-ref=\"breakout/c3\"",
            "#18306e",
            "#5f3c00",
            "#841048",
            "stroke-dasharray",
            "Against HEAD:",
        ] {
            assert!(svg.contains(want), "{want}");
        }
        let (code, _) = ryueda(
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
                "c.png",
            ],
        );
        assert_eq!(code, 0);
        assert!(
            std::fs::read(board.join("c.png"))
                .unwrap()
                .starts_with(b"\x89PNG")
        );
        // A plain render has no references.
        ryueda(
            &board,
            &run,
            daemon,
            &["render", "--block", "breakout", "--out", "p.svg"],
        );
        assert!(
            !std::fs::read_to_string(board.join("p.svg"))
                .unwrap()
                .contains("data-ref")
        );
        assert_eq!(
            ryueda(
                &board,
                &run,
                daemon,
                &[
                    "render",
                    "--rev",
                    "HEAD",
                    "--compare",
                    "HEAD",
                    "--out",
                    "x.svg"
                ]
            )
            .1["error"]["code"],
            "invalid_param"
        );
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// `scene --rev` (plan 13.A): the sheet as the revision draws it, read
/// only, with the commit; the working sheet hasn't what was deleted.
#[test]
fn a_scene_reads_a_revision_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = edited_breakout(&top, &run);
        let refs = |v: &Value| -> Vec<String> {
            v["result"]["owners"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| o["ref"].as_str().unwrap().to_owned())
                .collect()
        };
        let (code, then) = ryueda(
            &board,
            &run,
            daemon,
            &["scene", "--block", "breakout", "--rev", "HEAD"],
        );
        assert_eq!(code, 0, "{then}");
        assert_eq!(then["result"]["commit"].as_str().unwrap().len(), 40);
        let (code, now) = ryueda(&board, &run, daemon, &["scene", "--block", "breakout"]);
        assert_eq!(code, 0, "{now}");
        assert!(now["result"].get("commit").is_none());
        assert!(
            refs(&then).contains(&"breakout/c3".to_owned()),
            "deleted since HEAD"
        );
        assert!(!refs(&now).contains(&"breakout/c3".to_owned()));
        assert!(
            refs(&now).contains(&"breakout/r3".to_owned()),
            "added since HEAD"
        );
        assert!(!refs(&then).contains(&"breakout/r3".to_owned()));
        // `--rev working` is the working sheet.
        let (_, w) = ryueda(
            &board,
            &run,
            daemon,
            &["scene", "--block", "breakout", "--rev", "working"],
        );
        assert_eq!(w["result"]["owners"], now["result"]["owners"]);
        let (_, bad) = ryueda(&board, &run, daemon, &["scene", "--rev", "nope"]);
        assert_eq!(bad["error"]["code"], "rev_not_found", "{bad}");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// `scene --compare` (plan 13.A) over the edited breakout: r1 changed,
/// r3 added, c3 ghosted, J1 moved with a leader, the counts, both ways.
#[test]
fn a_compare_scene_marks_ghosts_and_counts_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = edited_breakout(&top, &run);
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &["scene", "--block", "breakout", "--compare", "HEAD"],
        );
        assert_eq!(code, 0, "{v}");
        let r = &v["result"];
        let mark = |reference: &str| {
            r["owners"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["ref"] == reference)
                .and_then(|o| o["mark"].as_str().map(str::to_owned))
        };
        assert_eq!(mark("breakout/r1").as_deref(), Some("changed"));
        assert_eq!(mark("breakout/r3").as_deref(), Some("added"));
        assert_eq!(mark("breakout/j1").as_deref(), Some("moved"));
        let ghosts: Vec<&str> = r["ghosts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["ref"].as_str().unwrap())
            .collect();
        assert!(ghosts.contains(&"breakout/c3"), "{ghosts:?}");
        assert!(
            r["leaders"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["ref"] == "breakout/j1")
        );
        assert!(r["counts"]["removed"].as_u64().unwrap() >= 1);
        assert!(r["sheets"][0]["counts"].is_object());
        assert_eq!(r["against"]["rev"], "HEAD");
        for bad in [
            vec!["scene", "--compare", "HEAD", "--rev", "HEAD"],
            vec!["scene", "--compare", "working"],
        ] {
            let (_, e) = ryueda(&board, &run, daemon, &bad);
            assert_eq!(e["error"]["code"], "invalid_param", "{bad:?}: {e}");
        }
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// `history.log` (plan 13.A): the project's commits newest first and what
/// is uncommitted, both ways; outside a repository, `not_a_git_repo`.
#[test]
fn history_lists_commits_and_what_is_uncommitted_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = edited_breakout(&top, &run);
        let (code, v) = ryueda(&board, &run, daemon, &["git", "log"]);
        assert_eq!(code, 0, "{v}");
        let commits = v["result"]["commits"].as_array().unwrap();
        let subjects: Vec<&str> = commits
            .iter()
            .map(|c| c["subject"].as_str().unwrap())
            .collect();
        assert_eq!(subjects[0], "laid out", "newest first: {subjects:?}");
        for c in commits {
            assert_eq!(c["id"].as_str().unwrap().len(), 40);
            assert_eq!(c["author"], "Test");
            assert!(c["time"].as_i64().is_some());
        }
        let uncommitted = v["result"]["uncommitted"].as_array().unwrap();
        assert!(
            uncommitted.iter().any(|f| f["path"]
                .as_str()
                .is_some_and(|p| p.ends_with("blocks/breakout/components/r3.json"))
                && f["change"] == "created"),
            "{uncommitted:?}"
        );
        let (_, one) = ryueda(&board, &run, daemon, &["git", "log", "--limit", "1"]);
        assert_eq!(one["result"]["commits"].as_array().unwrap().len(), 1);
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let alone = dir.path().join("alone");
    std::fs::create_dir_all(&alone).unwrap();
    assert_eq!(ryueda(&alone, &run, false, &["init"]).0, 0);
    let (code, v) = ryueda(&alone, &run, false, &["git", "log"]);
    assert_ne!(code, 0);
    assert_eq!(v["error"]["code"], "not_a_git_repo", "{v}");
}

#[test]
fn output_compare_pages_only_changed_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = edited_breakout(&top, &run);
    let (_, all) = ryueda(&board, &run, false, &["output", "--out", "all.pdf"]);
    let (code, v) = ryueda(
        &board,
        &run,
        false,
        &["output", "--compare", "HEAD", "--out", "c.pdf"],
    );
    assert_eq!(code, 0, "{v}");
    let pages = v["result"]["pages"].as_array().unwrap();
    assert!(!pages.is_empty());
    assert!(
        pages.len() < all["result"]["pages"].as_array().unwrap().len(),
        "the sensor's sheet is the same"
    );
    assert!(pages.iter().all(|p| p["block"] == "breakout"), "{pages:?}");
    assert!(
        std::fs::read(board.join("c.pdf"))
            .unwrap()
            .starts_with(b"%PDF")
    );
    // Nothing changed since the working files' own commit: no file.
    git(&top, &["add", "."]);
    git(&top, &["commit", "-q", "-m", "edits"]);
    let (code, v) = ryueda(
        &board,
        &run,
        false,
        &["output", "--compare", "HEAD", "--out", "none.pdf"],
    );
    assert_eq!((code, &v["result"]["unchanged"]), (0, &json!(true)), "{v}");
    assert!(!board.join("none.pdf").exists());
}

/// Three levels, breakout over sensor over a leaf, where only the leaf
/// changed: its sheets are the only pages, and the outline still reaches
/// them through the unchanged blocks above (which open the leaf's first
/// page).
#[test]
fn output_compare_bookmarks_a_leaf_under_unchanged_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    for args in [
        vec!["block", "create", "Decoupling", "--id", "leaf"],
        vec!["component", "add", "leaf", "--of", "c_100n", "--id", "c9"],
        vec!["connect", "leaf/c9/1", "rail:3V3"],
        vec!["connect", "leaf/c9/2", "rail:GND"],
        vec!["instance", "add", "sensor", "--of", "leaf", "--id", "d1"],
        vec!["layout"],
    ] {
        let (code, v) = ryueda(&board, &run, false, &args);
        assert_eq!(code, 0, "{args:?}: {v}");
    }
    git(&top, &["add", "."]);
    git(&top, &["commit", "-q", "-m", "three levels"]);
    let (code, v) = ryueda(
        &board,
        &run,
        false,
        &["component", "edit", "leaf/c9", "--value", "1u"],
    );
    assert_eq!(code, 0, "{v}");
    let (code, v) = ryueda(
        &board,
        &run,
        false,
        &["output", "--compare", "HEAD", "--out", "c.pdf"],
    );
    assert_eq!(code, 0, "{v}");
    let pages = v["result"]["pages"].as_array().unwrap();
    assert!(!pages.is_empty());
    assert!(pages.iter().all(|p| p["block"] == "leaf"), "{pages:?}");
    let pdf = String::from_utf8_lossy(&std::fs::read(board.join("c.pdf")).unwrap()).into_owned();
    for want in [
        "/Title (Breakout)",
        "/Title (Sensor (s1))",
        "/Title (Decoupling (d1))",
    ] {
        assert!(pdf.contains(want), "{want} in the outline");
    }
    for p in pages {
        let want = format!("/Title ({})", p["name"].as_str().unwrap());
        assert!(pdf.contains(&want), "{want} in the outline");
    }
}

#[test]
fn a_compare_is_set_on_a_participant() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = edited_breakout(&top, &run);
    // No daemon, nobody to show.
    assert_eq!(
        ryueda(&board, &run, false, &["compare", "HEAD"]).1["error"]["code"],
        "no_live_session"
    );
    let (code, v) = ryueda(&board, &run, true, &["compare", "HEAD"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["compare"]["rev"], "HEAD");
    let who = v["result"]["participant"].as_str().unwrap().to_owned();
    let (_, got) = ryueda(&board, &run, true, &["compare"]);
    assert_eq!(got["result"]["participant"], json!(who));
    assert_eq!(
        got["result"]["compare"]["commit"].as_str().unwrap().len(),
        40
    );
    let (_, list) = ryueda(&board, &run, true, &["participants"]);
    let me = list["result"]["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(who))
        .cloned()
        .unwrap();
    assert_eq!(me["compare"], "HEAD");
    for (args, code) in [
        (vec!["compare", "working"], "invalid_param"),
        (vec!["compare", "nope"], "rev_not_found"),
        (vec!["compare", "HEAD", "--off"], "usage"),
    ] {
        assert_eq!(
            ryueda(&board, &run, true, &args).1["error"]["code"],
            code,
            "{args:?}"
        );
    }
    let (_, off) = ryueda(&board, &run, true, &["compare", "--off"]);
    assert_eq!(off["result"]["compare"], Value::Null);
    ryueda(&board, &run, true, &["daemon", "stop"]);
}

#[test]
fn the_merge_driver_writes_over_ours_and_exits_by_outcome() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let comp = |refdes: &str, value: &str| {
        format!(
            "{{\n  \"format\": 1,\n  \"kind\": \"ryueda.component\",\n  \"of\": {{\n    \"id\": \"r\"\n  }},\n  \"refdes\": \"{refdes}\",\n  \"value\": \"{value}\"\n}}\n"
        )
    };
    let write = |name: &str, text: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, text).unwrap();
        p
    };
    let (b, o, t) = (
        write("b", &comp("R1", "1k")),
        write("o", &comp("R2", "1k")),
        write("t", &comp("R1", "2k")),
    );
    let out = ryueda_cmd(dir.path(), &run, false, &["git", "merge-driver"])
        .args([&b, &o, &t])
        .arg("blocks/x/components/r1.json")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty(), "prints nothing");
    assert_eq!(std::fs::read_to_string(&o).unwrap(), comp("R2", "2k"));
    // Both sides changed one value: exit 1, the record in ours' file.
    let o = write("o", &comp("R1", "3k"));
    let out = ryueda_cmd(dir.path(), &run, false, &["git", "merge-driver"])
        .args([&b, &o, &t])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&std::fs::read(&o).unwrap()).unwrap();
    assert_eq!(v["conflicts"]["/value"]["theirs"], "2k");
}

#[test]
fn board_files_merge_by_value_and_two_moves_of_one_part_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    // 15.A: J1 too near the edge (drc_edge_clearance); the merge is the point
    ok(&[
        "board",
        "place",
        "main",
        "J1",
        "--at",
        "1,10",
        "--allow-errors",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "board"]);
    git(&top, &["branch", "theirs"]);
    // Ours places U1 and moves J1; theirs places C1 and moves J1 elsewhere.
    ok(&["board", "place", "main", "U1", "--at", "10,10"]);
    ok(&["board", "place", "main", "J1", "--at", "2,10"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "ours"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&["board", "place", "main", "C1", "--at", "12,10"]);
    // 15.A: J1 too near the edge (drc_edge_clearance); the merge is the point
    ok(&[
        "board",
        "place",
        "main",
        "J1",
        "--at",
        "3,10",
        "--allow-errors",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "theirs"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
    assert!(!merged, "J1 moved both ways conflicts");
    // U1 and C1 merged with no conflict; J1's file holds the record.
    let placements = board.join("boards/main/placements");
    assert!(placements.join("s1.u1.json").is_file());
    assert!(placements.join("s1.c1.json").is_file());
    let j1: Value =
        serde_json::from_str(&std::fs::read_to_string(placements.join("j1.json")).unwrap())
            .unwrap();
    assert_eq!(j1["conflicts"]["/at"]["kind"], "value", "{j1}");
    assert_eq!(j1["at"], json!([2_000_000, 10_000_000]), "ours' in place");
}

#[test]
fn two_branches_adding_tracks_merge_and_one_track_edited_both_ways_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let pads = ok(&["board", "show", "main", "--pads"])["result"]["pads"].clone();
    let net = pads[0]["net"].as_str().unwrap().to_owned();
    ok(&[
        "board", "track", "add", "main", "--net", &net, "--layer", "top", "--path", "1,1", "2,1",
        "--id", "t0",
    ]);
    // ryueda 16.F: a via back-drilled on one side and locked on the
    // other merges with both.
    ok(&[
        "board", "via", "add", "main", "--net", &net, "--at", "25,15", "--id", "v0",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "board"]);
    git(&top, &["branch", "theirs"]);
    ok(&[
        "board", "track", "add", "main", "--net", &net, "--layer", "top", "--path", "1,3", "2,3",
        "--id", "t1",
    ]);
    ok(&["board", "track", "edit", "main", "t0", "--width", "0.3"]);
    ok(&["board", "via", "edit", "main", "v0", "--backdrill", "top"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "ours"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&[
        "board", "track", "add", "main", "--net", &net, "--layer", "bottom", "--path", "1,5",
        "2,5", "--id", "t2",
    ]);
    ok(&[
        "board", "via", "add", "main", "--net", &net, "--at", "5,5", "--id", "v1",
    ]);
    ok(&["board", "track", "edit", "main", "t0", "--width", "0.4"]);
    ok(&["board", "via", "edit", "main", "v0", "--lock"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "theirs"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "theirs"]);
    assert!(!merged, "t0's width edited both ways conflicts");
    let tracks = board.join("boards/main/tracks");
    assert!(tracks.join("t1.json").is_file() && tracks.join("t2.json").is_file());
    assert!(board.join("boards/main/vias/v1.json").is_file());
    let v0: Value = serde_json::from_str(
        &std::fs::read_to_string(board.join("boards/main/vias/v0.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(v0["backdrill"], serde_json::json!({"from": "top"}), "{v0}");
    assert_eq!(v0["locked"], true, "{v0}");
    assert_eq!(v0["format"], 4, "{v0}");
    let t0: Value =
        serde_json::from_str(&std::fs::read_to_string(tracks.join("t0.json")).unwrap()).unwrap();
    assert_eq!(t0["conflicts"]["/width_nm"]["kind"], "value", "{t0}");
}

/// A shove's files merge as track edits do (ryueda 8.B): a route that
/// shoved `pushme` merges cleanly with an edit of another track, and
/// conflicts at `pushme`'s points with a branch that moved them too.
#[test]
fn a_route_that_shoved_merges_with_other_edits_and_conflicts_at_the_shoved_track() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let pads = ok(&["board", "show", "main", "--pads"])["result"]["pads"].clone();
    let net_of = |r: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == r)
            .unwrap()["net"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (v33, other) = (net_of("main:R1/2"), net_of("main:R2/1"));
    ok(&[
        "board", "track", "add", "main", "--net", &other, "--layer", "top", "--path", "2,5",
        "28,5", "--id", "pushme",
    ]);
    ok(&[
        "board", "track", "add", "main", "--net", &other, "--layer", "top", "--path", "2,16",
        "28,16", "--id", "far",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "board"]);
    git(&top, &["branch", "far"]);
    git(&top, &["branch", "near"]);
    let v = ok(&[
        "board",
        "route",
        "main",
        "--net",
        &v33,
        "--from",
        "R1/2",
        "--to",
        "R2/2",
        "--layer",
        "top",
        "--through",
        "8,5.3",
        "--through",
        "16,5.3",
    ]);
    assert_eq!(
        v["result"]["shoved"][0]["reference"], "main:track/pushme",
        "{v}"
    );
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "route"]);
    git(&top, &["branch", "routed"]);
    // Another track edited on `far`: merges cleanly.
    git(&top, &["checkout", "-q", "far"]);
    ok(&["board", "track", "edit", "main", "far", "--width", "0.3"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "far"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, out) = git_try(&top, &[], &["merge", "-q", "far"]);
    assert!(merged, "a shove and another track's edit merge: {out}");
    // The shoved track's points moved on `near` too: one conflict there.
    git(&top, &["checkout", "-q", "near"]);
    ok(&[
        "board", "track", "edit", "main", "pushme", "--path", "2,4.5", "28,4.5",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "near"]);
    git(&top, &["checkout", "-q", "routed"]);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "near"]);
    assert!(!merged, "the shoved track moved both ways conflicts");
    let t: Value = serde_json::from_str(
        &std::fs::read_to_string(board.join("boards/main/tracks/pushme.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(t["conflicts"]["/points"]["kind"], "value", "{t}");
}

/// A stackup on one branch and routes on both merge (ryueda 7.A); two
/// stackups conflict as one value, never an interleaving of their layers.
#[test]
fn stackups_and_inner_routes_merge() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let pads = ok(&["board", "show", "main", "--pads"])["result"]["pads"].clone();
    let net = pads[0]["net"].as_str().unwrap().to_owned();
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "board"]);
    git(&top, &["branch", "theirs"]);
    ok(&["board", "edit", "main", "--layers", "4"]);
    ok(&[
        "board", "track", "add", "main", "--net", &net, "--layer", "in1", "--path", "1,1", "2,1",
        "--id", "t1",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "ours"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&[
        "board", "track", "add", "main", "--net", &net, "--layer", "top", "--path", "1,3", "2,3",
        "--id", "t2",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "theirs"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, err) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(merged, "{err}");
    let (_, v) = ryueda(&board, &run, false, &["check"]);
    let report = &v["result"];
    let ours = report["boards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["board"] == "board/main")
        .unwrap();
    assert!(
        ours["faults"]
            .as_array()
            .is_none_or(|f| f.iter().all(|x| x["severity"] != "error")),
        "{ours}"
    );
    // Two stackups made two ways: one conflict, the whole stackup.
    git(&top, &["branch", "-f", "theirs"]);
    ok(&["board", "edit", "main", "--layers", "6"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "six"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&["board", "edit", "main", "--layers", "8"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "eight"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(!merged, "two stackups conflict");
    let b: Value = serde_json::from_str(
        &std::fs::read_to_string(board.join("boards/main/board.json")).unwrap(),
    )
    .unwrap();
    let c = b["conflicts"].as_object().unwrap();
    assert_eq!(c.keys().collect::<Vec<_>>(), ["/stackup"], "{b}");
    assert_eq!(c["/stackup"]["kind"], "value", "{b}");
}

/// Two edits of one track's path conflict whole (ryueda 8.A): the path is
/// one value, never an interleaving of its edges.
#[test]
fn two_edits_of_one_tracks_path_conflict_whole() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let pads = ok(&["board", "show", "main", "--pads"])["result"]["pads"].clone();
    let net = pads[0]["net"].as_str().unwrap().to_owned();
    let tracks = board.join("boards/main/tracks");
    std::fs::create_dir_all(&tracks).unwrap();
    let write = |mid_y: i64| {
        let t = serde_json::json!({"format": 2, "kind": "ryueda.track", "layer": "top",
            "net": net, "width_nm": 250_000,
            "path": {"start": [1_000_000, 1_000_000], "edges": [
                {"type": "line", "to": [3_000_000, 1_000_000]},
                {"type": "arc", "mid": [4_000_000, mid_y], "to": [5_000_000, 1_000_000]}]}});
        std::fs::write(
            tracks.join("t1.json"),
            format!("{}\n", serde_json::to_string(&t).unwrap()),
        )
        .unwrap();
    };
    write(2_000_000);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "arc"]);
    git(&top, &["branch", "theirs"]);
    write(3_000_000);
    git(&top, &["commit", "-qam", "ours"]);
    git(&top, &["checkout", "-q", "theirs"]);
    write(500_000);
    git(&top, &["commit", "-qam", "theirs"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(!merged, "two paths conflict");
    let t: Value =
        serde_json::from_str(&std::fs::read_to_string(tracks.join("t1.json")).unwrap()).unwrap();
    let c = t["conflicts"].as_object().unwrap();
    assert_eq!(c.keys().collect::<Vec<_>>(), ["/path"], "{t}");
}

/// Rules from two branches (ryueda 7.B): different classes and waivers
/// merge; one default set two ways conflicts at that value alone.
#[test]
fn rules_from_two_branches_merge_by_value() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["class", "add", "Power", "--id", "power"]);
    ok(&["class", "add", "Signal", "--id", "signal"]);
    ok(&["board", "rules", "set", "main", "clearance=0.15mm"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "rules"]);
    git(&top, &["branch", "theirs"]);
    ok(&[
        "board",
        "rules",
        "set",
        "main",
        "--class",
        "power",
        "track_width=0.4mm",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "ours"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&[
        "board",
        "rules",
        "set",
        "main",
        "--class",
        "signal",
        "clearance=0.2mm",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "theirs"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, err) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(merged, "{err}");
    let r: Value = serde_json::from_str(
        &std::fs::read_to_string(board.join("boards/main/rules.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(r["classes"]["power"]["track_width_nm"], 400_000);
    assert_eq!(r["classes"]["signal"]["clearance_nm"], 200_000);
    git(&top, &["branch", "-f", "theirs"]);
    ok(&["board", "rules", "set", "main", "clearance=0.2mm"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "ours 2"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&["board", "rules", "set", "main", "clearance=0.3mm"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "theirs 2"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(!merged);
    let r: Value = serde_json::from_str(
        &std::fs::read_to_string(board.join("boards/main/rules.json")).unwrap(),
    )
    .unwrap();
    let c = r["conflicts"].as_object().unwrap();
    assert_eq!(
        c.keys().collect::<Vec<_>>(),
        ["/defaults/clearance_nm"],
        "{r}"
    );
}

/// 8.C's rules merge by their atoms: a class's `pair`, `length` and
/// `tune` are each one value, and so is each layer of its `layers`; two
/// branches editing different atoms merge, two editing one conflict at it.
#[test]
fn pair_length_and_layer_rules_merge_by_their_atoms() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v
    };
    let rules = || -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(board.join("boards/main/rules.json")).unwrap(),
        )
        .unwrap()
    };
    let set = |args: &[&str]| {
        let mut a = vec!["board", "rules", "set", "main", "--class", "hs"];
        a.extend(args);
        ok(&a);
    };
    let commit = |m: &str| {
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-qm", m]);
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["class", "add", "HS", "--id", "hs"]);
    set(&[
        "pair.gap=0.15mm",
        "length.max=50mm",
        "layer.top.track_width=0.3mm",
    ]);
    commit("rules");
    git(&top, &["branch", "theirs"]);
    // Different atoms: the pair on ours, the length and the bottom layer
    // on theirs.
    set(&["pair.skew_max=0.05mm"]);
    commit("ours");
    git(&top, &["checkout", "-q", "theirs"]);
    set(&["length.match=1mm", "layer.bottom.track_width=0.3mm"]);
    commit("theirs");
    git(&top, &["checkout", "-q", "main"]);
    let (merged, err) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(merged, "{err}");
    let r = rules();
    let hs = &r["classes"]["hs"];
    assert_eq!(hs["pair"]["skew_max_nm"], 50_000, "{r}");
    assert_eq!(hs["length"]["match_nm"], 1_000_000, "{r}");
    assert_eq!(hs["layers"]["bottom"]["track_width_nm"], 300_000, "{r}");
    // One atom, two edits: the pair's gap and its uncoupled length.
    git(&top, &["branch", "-f", "theirs"]);
    set(&["pair.gap=0.2mm"]);
    commit("ours 2");
    git(&top, &["checkout", "-q", "theirs"]);
    set(&["pair.uncoupled_max=2mm"]);
    commit("theirs 2");
    git(&top, &["checkout", "-q", "main"]);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(!merged);
    let r = rules();
    let c = r["conflicts"].as_object().unwrap();
    assert_eq!(c.keys().collect::<Vec<_>>(), ["/classes/hs/pair"], "{r}");
}

/// A project preset edited two ways in different fields merges clean
/// (ryueda 7.B).
#[test]
fn a_project_preset_merges_by_value() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v
    };
    ok(&["preset", "create", "acme-2l", "--from", "jlc-2l"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "preset"]);
    git(&top, &["branch", "theirs"]);
    ok(&["preset", "edit", "acme-2l", "clearance_nm=0.12mm"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "ours"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&["preset", "edit", "acme-2l", "edge_clearance_nm=0.3mm"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "theirs"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, err) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(merged, "{err}");
    let p: Value =
        serde_json::from_str(&std::fs::read_to_string(board.join("presets/acme-2l.json")).unwrap())
            .unwrap();
    assert_eq!(p["clearance_nm"], 120_000);
    assert_eq!(p["edge_clearance_nm"], 300_000);
}

/// Placement intent from two branches (ryueda 7.C): a constraint on one
/// side and a group on the other merge into one file; two constraint
/// lists for one part conflict whole, at `/constraints`.
#[test]
fn constraints_and_groups_merge_by_value() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "placed"]);
    git(&top, &["branch", "theirs"]);
    ok(&[
        "board", "place", "main", "R2", "--near", "R1/2", "--within", "5mm", "--at", "14,10",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "ours"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&["board", "place", "main", "R2", "--group", "pullups"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "theirs"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, err) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(merged, "{err}");
    let shown = ok(&["board", "show", "main"]);
    let r2 = shown["result"]["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["refdes"] == "R2")
        .unwrap()["placement"]
        .clone();
    assert_eq!(r2["group"], "pullups", "{r2}");
    assert_eq!(r2["constraints"][0]["near"], "R1/2", "{r2}");
    // Two constraint lists made two ways: one conflict, the whole list.
    git(&top, &["branch", "-f", "theirs"]);
    ok(&[
        "board", "place", "main", "R2", "--edge", "left", "--within", "20mm", "--at", "14,10",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "edge"]);
    git(&top, &["checkout", "-q", "theirs"]);
    ok(&[
        "board", "place", "main", "R2", "--near", "R1/1", "--within", "6mm", "--at", "14,10",
    ]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "near"]);
    git(&top, &["checkout", "-q", "main"]);
    let (merged, _) = git_try(&top, &[], &["merge", "-q", "--no-edit", "theirs"]);
    assert!(!merged, "two constraint lists conflict");
    let path = board.join("boards/main/placements");
    let file = std::fs::read_dir(&path)
        .unwrap()
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .find(|t| t.contains("conflicts"))
        .unwrap();
    let v: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(
        v["conflicts"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["/constraints"],
        "{v}"
    );
}

/// `board drc`, `board render` and `board scene` read a board as a
/// revision has it (ryueda 14.A), both ways.
#[test]
fn a_boards_drc_render_and_scene_read_at_a_revision() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        let ok = |args: &[&str]| -> Value {
            let (c, v) = ryueda(&board, &run, daemon, args);
            assert_eq!(c, 0, "{args:?}: {v}");
            v["result"].clone()
        };
        ok(&[
            "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
        ]);
        ok(&["board", "place", "main", "R1", "--at", "10,10"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-qm", "board"]);
        // The work tree's board gains a part HEAD doesn't have.
        ok(&["board", "place", "main", "C1", "--at", "20,10"]);
        // Every unplaced part is an error: both fail, each with its report,
        // and HEAD's names C1 where the work tree's doesn't.
        let report = |args: &[&str]| -> Value {
            let (c, v) = ryueda(&board, &run, daemon, args);
            assert_eq!(c, 1, "{args:?}: {v}");
            assert_eq!(v["error"]["code"], "check_failed", "{v}");
            let mut r = v["error"]["details"]["report"].clone();
            r["commit"] = v["error"]["details"]["commit"].clone();
            r
        };
        let then = report(&["board", "drc", "main", "--rev", "HEAD"]);
        let now = report(&["board", "drc", "main"]);
        assert_eq!(then["commit"].as_str().unwrap().len(), 40, "{then}");
        assert!(now["commit"].is_null());
        assert_eq!(then["counts"]["board_unplaced"], 7, "{then}");
        assert_eq!(now["counts"]["board_unplaced"], 6, "{now}");
        assert_ne!(then["findings"], now["findings"]);
        // A passing DRC at the revision answers with its commit.
        let clear = ok(&[
            "board",
            "drc",
            "main",
            "--rev",
            "HEAD",
            "--code",
            "drc_clearance",
        ]);
        assert_eq!(clear["errors"], 0);
        assert_eq!(clear["commit"], then["commit"]);
        let png = ok(&[
            "board", "render", "main", "--rev", "HEAD", "--out", "then.png",
        ]);
        assert_eq!(png["commit"], then["commit"]);
        let bytes = std::fs::read(board.join("then.png")).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));
        let sc = ok(&["board", "scene", "main", "--rev", "HEAD"]);
        assert_eq!(sc["commit"], then["commit"]);
        let (code, refused) = ryueda(
            &board,
            &run,
            daemon,
            &["board", "scene", "main", "--rev", "nope"],
        );
        assert_eq!(code, 1);
        assert_eq!(refused["error"]["code"], "rev_not_found");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// `check --against` lists each board's DRC change, and only that (plan
/// 14.B): C1 placed since the commit, its `board_unplaced` finding gone.
#[test]
fn check_against_lists_each_boards_drc_change() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        let ok = |args: &[&str]| -> Value {
            let (c, v) = ryueda(&board, &run, daemon, args);
            assert_eq!(c, 0, "{args:?}: {v}");
            v["result"].clone()
        };
        ok(&[
            "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
        ]);
        ok(&["board", "place", "main", "R1", "--at", "10,10"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-qm", "board"]);
        ok(&["board", "place", "main", "C1", "--at", "20,10"]);
        let (_, v) = ryueda(&board, &run, daemon, &["check", "--against", "HEAD"]);
        let report = v["result"].clone();
        let b = &report["against"]["boards"][0];
        assert_eq!(b["board"], "main", "{report}");
        assert!(
            b["drc"]["gone"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "board_unplaced"),
            "{b}"
        );
        assert!(b.get("objects").is_none(), "check lists DRC only: {b}");
        assert!(b.get("counts").is_none(), "{b}");
    }
}

/// `git diff` reads a board's placement by reference (plan 14.B): the
/// part's occurrence and place in millimetres, not raw keys.
#[test]
fn git_diff_reads_boards_by_reference() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let exe = assert_cmd::cargo::cargo_bin("ryueda");
    let exe = exe.to_string_lossy().replace('\\', "/");
    git(
        &top,
        &[
            "config",
            "diff.ryueda.textconv",
            &format!("'{exe}' git textconv"),
        ],
    );
    let ok = |args: &[&str]| {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "board"]);
    ok(&["board", "place", "main", "R1", "--at", "12,10"]);
    let placements = board.join("boards/main/placements");
    let file = std::fs::read_dir(&placements)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let stem = file.file_stem().unwrap().to_str().unwrap().to_owned();
    let occ = stem.replace('.', "/");
    let out = git_command(&top)
        .args(["diff", "--no-color", "--", file.to_str().unwrap()])
        .output()
        .unwrap();
    let diff = String::from_utf8(out.stdout).unwrap();
    assert!(
        diff.contains(&format!("-placed {occ} = top at 10 mm, 10 mm, 0 deg")),
        "{diff}"
    );
    assert!(
        diff.contains(&format!("+placed {occ} = top at 12 mm, 10 mm, 0 deg")),
        "{diff}"
    );
}

/// `diff --boards` lists a board's objects by reference, both ways, and
/// `--board` by name with `--drc` (plan 14.B).
#[test]
fn diff_lists_a_boards_objects_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        let ok = |args: &[&str]| -> Value {
            let (c, v) = ryueda(&board, &run, daemon, args);
            assert_eq!(c, 0, "{args:?}: {v}");
            v["result"].clone()
        };
        ok(&[
            "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
        ]);
        ok(&["board", "place", "main", "R1", "--at", "10,10"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-qm", "board"]);
        ok(&[
            "board",
            "place",
            "main",
            "R1",
            "--at",
            "12,10",
            "--rotation",
            "90",
        ]);
        let v = ok(&["diff", "--boards"]);
        let o = &v["boards"][0]["objects"][0];
        assert_eq!(o["ref"], "main:R1", "{v}");
        assert_eq!(o["moved"]["by"], json!([2_000_000, 0]), "{o}");
        assert_eq!(o["rotated"]["to"], 90_000, "{o}");
        // Back the other way: from the working files to HEAD.
        let back = ok(&["diff", "--from", "working", "--to", "HEAD", "--boards"]);
        assert_eq!(
            back["boards"][0]["objects"][0]["moved"]["by"],
            json!([-2_000_000, 0]),
            "{back}"
        );
        // Plain: counted, not listed.
        let plain = ok(&["diff"]);
        assert_eq!(plain["boards"][0]["counts"]["placements"]["changed"], 1);
        assert!(plain["boards"][0].get("objects").is_none());
        // --board by name, and --drc.
        let one = ok(&["diff", "--board", "Main", "--drc"]);
        assert_eq!(one["boards"][0]["board"], "main", "{one}");
        assert!(one["boards"][0]["drc"]["appeared"].is_array(), "{one}");
    }
}

/// DRC lists 1,000 findings of a code (#1358). `diff --drc` compares every
/// finding all the same, a design review's brief counts them, and one
/// adopted in a review is still reported once the list leaves it out
/// (#2853).
#[test]
fn findings_past_drcs_cap_neither_appear_nor_go() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| -> Value {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v["result"].clone()
    };
    let commit = |m: &str| {
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-qm", m]);
    };
    // Holes under the least drill, off the board: an error each.
    let holes = |name: &str, n: i64, y: i64| {
        let ops: Vec<Value> = (0..n)
            .map(|i| {
                json!({
                    "at": [-5_000_000 - (i % 50) * 1_000_000, y + (i / 50) * 1_000_000],
                    "drill": "0.3",
                    "id": format!("{name}{i:04}"),
                })
            })
            .collect();
        std::fs::write(board.join("holes.json"), json!(ops).to_string()).unwrap();
        ok(&[
            "board",
            "hole",
            "add",
            "main",
            "--ops",
            "@holes.json",
            "--allow-errors",
            "--brief",
        ]);
        std::fs::remove_file(board.join("holes.json")).unwrap();
    };
    // The drill findings `board drc` lists, in its order.
    let listed = || -> Vec<String> {
        let (_, v) = ryueda(&board, &run, false, &["board", "drc", "main"]);
        v["error"]["details"]["report"]["findings"]
            .as_array()
            .unwrap_or_else(|| panic!("{v}"))
            .iter()
            .filter(|f| f["code"] == "drc_drill")
            .map(|f| f["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let drill = |l: &Value| -> usize {
        l.as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "drc_drill")
            .count()
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    commit("board");
    holes("h", 1_000, 0);
    let last = listed().pop().unwrap();
    ok(&["review", "record", "add", "--id", "r1", "--board", "main"]);
    ok(&[
        "review", "record", "finding", "r1", "--from", &last, "--board", "main",
    ]);
    commit("as many as DRC lists");
    // Thirty more, listed first: thirty of the old ones are left out.
    holes("a", 30, 30_000_000);
    let now = listed();
    assert_eq!(now.len(), 1_000);
    assert!(!now.contains(&last), "the adopted one is past the cap");

    let d = ok(&["diff", "--board", "main", "--drc"])["boards"][0]["drc"].clone();
    assert_eq!(drill(&d["appeared"]), 30, "{d}");
    assert_eq!(drill(&d["gone"]), 0, "{d}");
    assert!(d.get("truncated").is_none(), "{d}");
    // Past the cap itself, the answer says how many it leaves out.
    let d =
        ok(&["diff", "--from", "HEAD~1", "--board", "main", "--drc"])["boards"][0]["drc"].clone();
    assert_eq!(drill(&d["appeared"]), 1_000);
    assert_eq!(
        d["truncated"]["appeared"]["drc_drill"], 30,
        "{}",
        d["truncated"]
    );
    assert!(d["truncated"].get("gone").is_none(), "{}", d["truncated"]);

    let shown = ok(&["review", "record", "show", "r1"]);
    assert_eq!(shown["findings"][0]["cleared"], false, "{shown}");
    let b = ok(&["review", "brief", "--board", "main"]);
    let list = b["board"]["drc"].as_array().unwrap().len() as u64;
    assert_eq!(b["board"]["truncated"]["drc_drill"], 30);
    let past: u64 = b["board"]["truncated"]
        .as_object()
        .unwrap()
        .values()
        .map(|n| n.as_u64().unwrap())
        .sum();
    assert_eq!(b["coverage"]["board"]["drc"]["findings"], list + past);
}

/// `board scene --compare` marks the working board against a revision,
/// both ways (plan 14.B): R1 moved since the commit is `moved`, with its
/// old place a ghost and a leader; `--rev` and `working` are refused.
#[test]
fn a_board_compare_scene_marks_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        let ok = |args: &[&str]| -> Value {
            let (c, v) = ryueda(&board, &run, daemon, args);
            assert_eq!(c, 0, "{args:?}: {v}");
            v["result"].clone()
        };
        ok(&[
            "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
        ]);
        ok(&["board", "place", "main", "R1", "--at", "10,10"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-qm", "board"]);
        ok(&["board", "place", "main", "R1", "--at", "12,10"]);
        let v = ok(&["board", "scene", "main", "--compare", "HEAD"]);
        assert_eq!(v["against"]["rev"], "HEAD", "{}", v["against"]);
        assert_eq!(v["against"]["commit"].as_str().unwrap().len(), 40);
        assert_eq!(v["marks"]["main:R1"], "moved", "{}", v["marks"]);
        assert!(
            v["ghosts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|g| g["ref"] == "main:R1"),
            "{}",
            v["ghosts"]
        );
        assert_eq!(
            v["leaders"],
            json!([{"ref": "main:R1", "from": [10_000_000, 10_000_000], "to": [12_000_000, 10_000_000]}])
        );
        assert_eq!(v["counts"]["moved"], 1);
        let fails = |args: &[&str], code: &str| {
            let (c, v) = ryueda(&board, &run, daemon, args);
            assert_ne!(c, 0, "{args:?}: {v}");
            assert_eq!(v["error"]["code"], code, "{args:?}: {v}");
            v
        };
        let r = fails(
            &[
                "board",
                "scene",
                "main",
                "--compare",
                "HEAD",
                "--rev",
                "HEAD",
            ],
            "invalid_param",
        );
        assert_eq!(r["error"]["details"]["param"], "compare");
        fails(
            &["board", "scene", "main", "--compare", "working"],
            "invalid_param",
        );
        fails(
            &["board", "scene", "main", "--compare", "nope"],
            "rev_not_found",
        );
        // The render: each marked owner's and ghost's group keyed by its
        // reference.
        let r = ok(&[
            "board",
            "render",
            "main",
            "--compare",
            "HEAD",
            "--out",
            "compare.svg",
        ]);
        assert_eq!(r["compare"]["counts"]["moved"], 1, "{r}");
        let svg = std::fs::read_to_string(board.join("compare.svg")).unwrap();
        assert!(svg.contains("data-ref=\"main:R1\""), "a ref");
        assert!(svg.contains(":ghost\" data-ref=\"main:R1\""), "a ghost");
        assert!(svg.contains("data-layer=\"leader\""), "a leader");
        fails(
            &[
                "board",
                "render",
                "main",
                "--compare",
                "HEAD",
                "--rev",
                "HEAD",
                "--out",
                "x.svg",
            ],
            "invalid_param",
        );
        let n = fails(
            &[
                "board",
                "render",
                "main",
                "--compare",
                "HEAD",
                "--net",
                "sda",
                "--out",
                "x.svg",
            ],
            "invalid_param",
        );
        assert_eq!(n["error"]["details"]["param"], "compare");
    }
}

/// The one IPC-2581 file an export wrote into `dir`.
fn xml_in(dir: &Path) -> String {
    let f = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(".ipc2581.xml"))
        .unwrap_or_else(|| panic!("no IPC-2581 file in {}", dir.display()));
    std::fs::read_to_string(f.path()).unwrap()
}

/// IPC-2581's time (ryueda 9.A): a board as HEAD has it exports with
/// HEAD's commit time; once the board is edited and not committed, with
/// the time now. In process and through the daemon.
#[test]
fn ipc2581_takes_the_commits_time_only_while_the_board_is_committed() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &[
                "board", "create", "B", "--design", "board", "--rect", "20,15", "--id", "gitbrd01",
            ],
        );
        assert_eq!(code, 0, "{v}");
        git(&top, &["add", "."]);
        let out = git_command(&top)
            .env("GIT_COMMITTER_DATE", "2020-01-02T03:04:05Z")
            .args(["commit", "-q", "-m", "board"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let time = |out: &str| {
            let (code, v) = ryueda(
                &board,
                &run,
                daemon,
                &[
                    "board",
                    "export",
                    "gitbrd01",
                    "--out",
                    out,
                    "--format",
                    "ipc2581",
                    "--allow-errors",
                ],
            );
            assert_eq!(code, 0, "{v}");
            let xml = xml_in(&board.join(out));
            let at = xml.find("origination=\"").unwrap() + 13;
            xml[at..at + 20].to_owned()
        };
        assert_eq!(time("a"), "2020-01-02T03:04:05Z");
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &["board", "edit", "gitbrd01", "--name", "C"],
        );
        assert_eq!(code, 0, "{v}");
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &[
                "board",
                "export",
                "gitbrd01",
                "--out",
                "b",
                "--format",
                "ipc2581",
                "--allow-errors",
            ],
        );
        assert_eq!(code, 0, "{v}");
        let xml = xml_in(&board.join("b"));
        assert!(
            !xml.contains("2020-01-02T03:04:05Z"),
            "an edited board isn't HEAD's"
        );
    }
}

/// Plan 18.A, review of PR #1632: at a revision, `output --date` is
/// honoured (and checked), and `{commit_date}` is that commit's date,
/// in `output` and `scene` both ways.
#[test]
fn title_dates_are_read_at_a_revision_both_ways() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        std::fs::write(
            board.join("dated.json"),
            r#"{"name": "Dated", "variants": {"first": {"size": [100000000, 20000000], "cells": [{"rect": [0, 0, 50000000, 20000000], "text": "C {commit_date}", "size": 3500000}, {"rect": [50000000, 0, 100000000, 20000000], "text": "O {output_date}", "size": 3500000}]}}}"#,
        )
        .unwrap();
        for args in [
            vec!["title-block", "put", "dated", "--json", "@dated.json"],
            vec!["style", "title-block", "set", "--template", "dated"],
            vec!["layout"],
        ] {
            let (code, v) = ryueda(&board, &run, false, &args);
            assert_eq!(code, 0, "{args:?}: {v}");
        }
        git(&top, &["add", "."]);
        git(&top, &["commit", "-q", "-m", "a dated title block"]);
        // The commit's date (gitrepo's fixed 2026-01-01), at HEAD.
        let (code, s) = ryueda(&board, &run, daemon, &["scene", "--rev", "HEAD"]);
        assert_eq!(code, 0, "{s}");
        assert!(s.to_string().contains("C 2026-01-01"), "{s}");
        let pdf = |name: &str, extra: &[&str]| {
            let mut a = vec!["output", "--rev", "HEAD", "--out", name];
            a.extend_from_slice(extra);
            let (code, v) = ryueda(&board, &run, daemon, &a);
            assert_eq!(code, 0, "{a:?}: {v}");
            std::fs::read(board.join(name)).unwrap()
        };
        let undated = pdf("a.pdf", &[]);
        let dated = pdf("b.pdf", &["--date", "2026-12-15"]);
        assert_ne!(undated, dated, "--date at --rev is drawn");
        assert_eq!(dated, pdf("c.pdf", &["--date", "2026-12-15"]));
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &[
                "output",
                "--rev",
                "HEAD",
                "--out",
                "d.pdf",
                "--date",
                "15/12/2026",
            ],
        );
        assert_eq!(code, 1, "{v}");
        assert_eq!(v["error"]["code"], "invalid_param", "{v}");
        if daemon {
            ryueda(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// ryueda 15.C (question 1912): an answer schema names every key the
/// answer has, unless it is a write's (whose own keys stay open), and the
/// keys it requires are there. In a repository, so `diff` and `merge
/// status` answer.
#[test]
fn the_answer_schemas_match_the_answers() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let ok = |args: &[&str]| {
        let (c, v) = ryueda(&board, &run, false, args);
        assert_eq!(c, 0, "{args:?}: {v}");
        v["result"].clone()
    };
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "board"]);
    std::fs::write(
        board.join("ops.json"),
        r#"[{"method":"net.add","params":{"block":"breakout","name":"SPARE1","id":"spare1"}}]"#,
    )
    .unwrap();
    let check = |method: &str, answer: &Value| {
        let schema = ryueda::schema::answer::of(method)
            .unwrap_or_else(|| panic!("{method}: no answer schema"));
        let props = schema["properties"].as_object().unwrap();
        if schema["additionalProperties"] == json!(false) {
            for key in answer.as_object().unwrap().keys() {
                assert!(
                    props.contains_key(key),
                    "{method}: {key} isn't in its schema: {answer}"
                );
            }
        }
        for key in schema["required"].as_array().into_iter().flatten() {
            assert!(
                answer.get(key.as_str().unwrap()).is_some(),
                "{method}: {key} missing: {answer}"
            );
        }
        if let Some(c) = props.get("schema").and_then(|s| s.get("const")) {
            assert_eq!(&answer["schema"], c, "{method}");
        }
    };
    let cases: &[(&str, &[&str])] = &[
        (
            "board.via.add",
            &[
                "board",
                "via",
                "add",
                "main",
                "--net",
                "rail:gnd",
                "--at",
                "25,15",
                "--dry-run",
            ],
        ),
        ("batch", &["batch", "ops.json", "--dry-run"]),
        ("batch", &["batch", "ops.json"]),
        ("diff", &["diff"]),
        ("board.list", &["board", "list"]),
        ("resolve", &["resolve", "board:breakout/r1"]),
        (
            "resolve",
            &["resolve", "board:breakout/r1", "--rev", "HEAD"],
        ),
        ("lib.uses", &["lib", "uses"]),
        ("render", &["render", "--out", "breakout.svg"]),
        ("scene", &["scene", "--block", "breakout"]),
        (
            "board.render",
            &[
                "board", "render", "main", "--out", "top.png", "--size", "200",
            ],
        ),
        ("board.scene", &["board", "scene", "main"]),
    ];
    for (method, args) in cases {
        check(method, &ok(args));
    }
    // The unplaced parts fail the check: its report is the error's.
    let (_, v) = ryueda(&board, &run, false, &["check"]);
    check("check", &v["result"]);
    // A merge in progress, for `merge status`.
    git(&top, &["checkout", "-qb", "other"]);
    ok(&["board", "place", "main", "R1", "--at", "12,10"]);
    git(&top, &["commit", "-qam", "other"]);
    git(&top, &["checkout", "-q", "-"]);
    ok(&["board", "place", "main", "R1", "--at", "14,10"]);
    git(&top, &["commit", "-qam", "ours"]);
    let _ = git_try(&top, &[], &["merge", "other"]);
    let (_, v) = ryueda(&board, &run, false, &["merge", "status"]);
    check("merge.status", &v["result"]);
    assert!(ryueda::schema::answer::of("board.render").is_some());
    assert!(
        ryueda::schema::answer::of("net.show").is_none(),
        "only these answers are typed (question 1912)"
    );
}
