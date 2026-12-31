//! Scratch: how long `history.log` takes, and how long another request
//! waits meanwhile (#2598).
use assert_cmd::cargo::cargo_bin;
use interprocess::local_socket::{Stream, prelude::*};
use ryucad::doc::project::find_root;
use ryucad::endpoint::{Endpoint, RUNTIME_DIR_VAR};
use ryucad::proto::{Request, parse_rpc_response, rpc_request};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn ask(conn: &Stream, req: &Request) -> Value {
    let mut w = conn;
    w.write_all(format!("{}\n", rpc_request(1, req)).as_bytes())
        .unwrap();
    let mut line = String::new();
    BufReader::new(conn).read_line(&mut line).unwrap();
    parse_rpc_response(&line).unwrap()
}

fn git(root: &Path, args: &[&str], stdin: &str) {
    let mut c = ryupdm::git_env::isolated()
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(root)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    assert!(c.wait().unwrap().success(), "git {args:?}");
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1e4).round() / 10.0
}

/// One `history.log` of the part on `a`, while `b` asks for the parts one
/// after another: how long the history took, the longest `b` waited, and
/// how many answers `b` had meanwhile.
fn round(a: &Stream, b: Stream) -> (Duration, Duration, usize, Stream) {
    let done = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    let stop = done.clone();
    let other = std::thread::spawn(move || {
        ask(&b, &Request::PartList {});
        tx.send(()).unwrap();
        let (mut worst, mut n) = (Duration::ZERO, 0);
        while !stop.load(Ordering::SeqCst) {
            let t = Instant::now();
            ask(&b, &Request::PartList {});
            worst = worst.max(t.elapsed());
            n += 1;
        }
        (worst, n, b)
    });
    rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    let t = Instant::now();
    let v = ask(
        a,
        &Request::HistoryLog {
            part: Some("p".into()),
            limit: None,
        },
    );
    let took = t.elapsed();
    done.store(true, Ordering::SeqCst);
    assert_eq!(v["commits"].as_array().unwrap().len(), 1, "{v}");
    let (worst, n, b) = other.join().unwrap();
    (took, worst, n, b)
}

#[test]
fn history_load() {
    for commits in [2_500, 50_000] {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let run = dir.path().join("run");
        let cli = |args: &[&str]| {
            let st = Command::new(cargo_bin("ryucad"))
                .args(args)
                .current_dir(&project)
                .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
                .env(RUNTIME_DIR_VAR, &run)
                .output()
                .unwrap();
            assert!(st.status.success(), "{args:?} {st:?}");
        };
        cli(&["init"]);
        let root = find_root(&project).unwrap();
        // SAFETY: the test's one thread so far.
        unsafe { std::env::set_var(RUNTIME_DIR_VAR, &run) };
        let mut daemon = Command::new(cargo_bin("ryucad"))
            .args(["daemon", "run", "--idle-timeout", "600"])
            .current_dir(&root)
            .env("RYUCAD_CONFIG_DIR", dir.path().join("config"))
            .env("RYUCAD_CACHE_DIR", dir.path().join("cache"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let connect = || {
            let e: Endpoint = Endpoint::for_project(&root).unwrap();
            Stream::connect(e.name().unwrap().into_owned()).ok()
        };
        while connect().is_none() {
            assert!(Instant::now() < end, "no daemon");
            std::thread::sleep(Duration::from_millis(20));
        }
        let (a, mut b) = (connect().unwrap(), connect().unwrap());
        let made = Request::from_rpc("part.create", Some(json!({"part": "p"}))).unwrap();
        ask(&a, &made);
        git(&root, &["init", "-q", "-b", "main"], "");
        git(&root, &["add", "."], "");
        git(&root, &["commit", "-q", "-m", "p"], "");
        // Every later commit changes one file that isn't the project's.
        let mut s = String::new();
        for n in 1..commits {
            let text = format!("{n}\n");
            s += &format!(
                "commit refs/heads/main\ncommitter T <t@example.com> {} +0000\ndata 0\n{}M 100644 inline notes.txt\ndata {}\n{text}\n",
                1_800_000_000 + n,
                if n == 1 {
                    "from refs/heads/main^0\n"
                } else {
                    ""
                },
                text.len()
            );
        }
        git(&root, &["fast-import", "--quiet"], &s);
        git(&root, &["reset", "-q", "--hard"], "");
        // Alone, for scale.
        let mut alone = Duration::ZERO;
        for _ in 0..50 {
            let t = Instant::now();
            ask(&b, &Request::PartList {});
            alone = alone.max(t.elapsed());
        }
        println!(
            "LOAD {commits} commits: part.list alone, longest of 50: {} ms",
            ms(alone)
        );
        for k in 0..5 {
            // A new head, so nothing kept answers the first call.
            git(&root, &["commit", "-q", "--allow-empty", "-m", "on"], "");
            for call in ["first", "again"] {
                let (took, worst, n, back) = round(&a, b);
                b = back;
                println!(
                    "LOAD {commits} commits, round {k}, {call}: history.log {} ms; other request's longest wait {} ms, {n} answered",
                    ms(took),
                    ms(worst)
                );
            }
        }
        ask(&a, &Request::DaemonShutdown {});
        let _ = daemon.wait();
    }
}
