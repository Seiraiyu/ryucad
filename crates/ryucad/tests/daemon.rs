//! The daemon on its own: started by hand, spoken to over its socket.

use assert_cmd::cargo::cargo_bin;
use interprocess::local_socket::{Stream, prelude::*};
use ryucad::doc::project::{find_root, write_atomic};
use ryucad::endpoint::{Endpoint, RUNTIME_DIR_VAR};
use ryucad::proto::{Request, parse_rpc_response, rpc_request};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A project with its own runtime folder, so tests never share daemons.
struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    run: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let run = dir.path().join("run");
    let st = Command::new(cargo_bin("ryucad"))
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .arg("init")
        .current_dir(&project)
        .output()
        .unwrap();
    assert!(st.status.success());
    // The root exactly as the daemon finds it, so both name the same endpoint.
    let root = find_root(&project).unwrap();
    Fixture {
        _dir: dir,
        root,
        run,
    }
}

impl Fixture {
    fn endpoint(&self) -> Endpoint {
        with_env(&self.run, || Endpoint::for_project(&self.root).unwrap())
    }

    fn start(&self, idle: u64) -> Child {
        self.start_with(idle, &[])
    }

    /// Where a daemon [`Fixture::start`] started writes its log.
    fn log(&self) -> PathBuf {
        self.run.with_file_name("daemon.log")
    }

    /// [`Fixture::start`], with `env` in the daemon's environment.
    fn start_with(&self, idle: u64, env: &[(&str, &str)]) -> Child {
        let child = Command::new(cargo_bin("ryucad"))
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(["daemon", "run", "--idle-timeout", &idle.to_string()])
            .envs(env.iter().copied())
            .current_dir(&self.root)
            .env(RUNTIME_DIR_VAR, &self.run)
            .env("RYUCAD_CONFIG_DIR", self.run.with_file_name("config"))
            .env("RYUCAD_CACHE_DIR", self.run.with_file_name("cache"))
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(self.log()).unwrap())
            .spawn()
            .unwrap();
        self.wait_until(|| self.connect().is_some());
        child
    }

    fn connect(&self) -> Option<Stream> {
        Stream::connect(self.endpoint().name().unwrap().into_owned()).ok()
    }

    fn wait_until(&self, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `f` with the runtime folder set to `run`. Tests run in threads of
/// one process, so the variable is only ever set under a lock.
fn with_env<T>(run: &Path, f: impl FnOnce() -> T) -> T {
    let _g = ENV.lock().unwrap_or_else(|p| p.into_inner());
    // SAFETY: no other thread reads or writes the environment meanwhile.
    unsafe { std::env::set_var(RUNTIME_DIR_VAR, run) };
    f()
}

fn ask(conn: &Stream, req: &Request) -> ryucad::error::Result<Value> {
    let mut w = conn;
    w.write_all(format!("{}\n", rpc_request(1, req)).as_bytes())
        .unwrap();
    let mut line = String::new();
    BufReader::new(conn).read_line(&mut line).unwrap();
    parse_rpc_response(&line)
}

/// Every file under `root` but Git's own, with its bytes.
fn tree(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let path = e.unwrap().path();
            if path.file_name().is_some_and(|n| n == ".git") {
            } else if path.is_dir() {
                dirs.push(path);
            } else {
                files.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    files
}

fn exited(child: &mut Child, within: Duration) -> bool {
    let t = Instant::now();
    while t.elapsed() < within {
        if child.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn serves_requests_and_shuts_down() {
    let f = fixture();
    let mut child = f.start(60);
    let conn = f.connect().unwrap();
    let status = ask(&conn, &Request::DaemonStatus { timings: false }).unwrap();
    assert_eq!(status["pid"], child.id());
    assert_eq!(status["version"]["protocol"], 5);
    ask(
        &conn,
        &Request::PartCreate {
            part: "p".into(),
            kind: None,
        },
    )
    .unwrap();
    let list = ask(&conn, &Request::PartList {}).unwrap();
    assert_eq!(list["parts"][0]["part"], "p");
    let e = ask(
        &conn,
        &Request::PartCreate {
            part: "p".into(),
            kind: None,
        },
    )
    .unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::DuplicateId);
    // Several connections at once are served.
    let other = f.connect().unwrap();
    assert!(ask(&other, &Request::PartList {}).is_ok());
    ask(&conn, &Request::DaemonShutdown {}).unwrap();
    assert!(exited(&mut child, Duration::from_secs(10)));
    assert!(f.connect().is_none());
}

#[test]
fn one_daemon_per_project() {
    let f = fixture();
    let mut first = f.start(60);
    let second = Command::new(cargo_bin("ryucad"))
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["daemon", "run"])
        .current_dir(&f.root)
        .env(RUNTIME_DIR_VAR, &f.run)
        .env("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"))
        .env("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"))
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(v["error"]["code"], "daemon");
    assert_eq!(second.status.code(), Some(4));
    ask(&f.connect().unwrap(), &Request::DaemonShutdown {}).unwrap();
    assert!(exited(&mut first, Duration::from_secs(10)));
}

#[test]
fn exits_when_idle_or_when_the_project_goes() {
    let f = fixture();
    let mut child = f.start(1);
    assert!(exited(&mut child, Duration::from_secs(10)));
    let mut child = f.start(60);
    std::fs::remove_file(f.root.join("ryucad.json")).unwrap();
    assert!(exited(&mut child, Duration::from_secs(10)));
}

#[cfg(unix)]
#[test]
fn a_stale_socket_is_replaced() {
    let f = fixture();
    let mut child = f.start(60);
    // Kill it without letting it clean up.
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(Path::new(&f.endpoint().address).exists());
    let mut again = f.start(60);
    ask(&f.connect().unwrap(), &Request::DaemonShutdown {}).unwrap();
    assert!(exited(&mut again, Duration::from_secs(10)));
}

/// #2818: the runtime folder deleted under a daemon leaves it running with
/// no socket, and the next command starts another at the same address. The
/// first, going idle, leaves the other's socket alone.
#[cfg(unix)]
#[test]
fn a_daemon_going_idle_leaves_anothers_socket() {
    let f = fixture();
    let mut first = f.start(3);
    std::fs::remove_dir_all(&f.run).unwrap();
    assert!(f.connect().is_none());
    let mut second = f.start(60);
    assert!(first.try_wait().unwrap().is_none(), "both run");
    assert!(exited(&mut first, Duration::from_secs(20)));
    let conn = f.connect().expect("the second still answers");
    ask(&conn, &Request::DaemonShutdown {}).unwrap();
    assert!(exited(&mut second, Duration::from_secs(10)));
    // And it takes its own with it.
    assert!(!Path::new(&f.endpoint().address).exists());
}

/// Runs the CLI in the fixture's project with its runtime folder.
fn cli(f: &Fixture, args: &[&str]) -> Value {
    let out = Command::new(cargo_bin("ryucad"))
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(args)
        .current_dir(&f.root)
        .env(RUNTIME_DIR_VAR, &f.run)
        .env("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"))
        .env("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"))
        .env("RYUCAD_IDLE_TIMEOUT", "60")
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

/// [`cli`], with `RYUCAD_APP` set to `app`.
fn cli_with_app(f: &Fixture, app: &Path, args: &[&str]) -> (Value, Option<i32>) {
    let out = Command::new(cargo_bin("ryucad"))
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(args)
        .current_dir(&f.root)
        .env(RUNTIME_DIR_VAR, &f.run)
        .env("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"))
        .env("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"))
        .env("RYUCAD_IDLE_TIMEOUT", "60")
        .env(ryucad::client::APP_VAR, app)
        .output()
        .unwrap();
    (
        serde_json::from_slice(&out.stdout).unwrap(),
        out.status.code(),
    )
}

#[test]
fn open_starts_the_app_when_no_window_is_attached() {
    let f = fixture();
    // Any program stands in for the app: this one, which exits at once.
    let (r, _) = cli_with_app(&f, &cargo_bin("ryucad"), &["open"]);
    assert_eq!(r["result"]["opened"], "new", "{r}");
    assert_eq!(r["result"]["dir"], serde_json::json!(f.root));
    assert!(r["result"]["pid"].as_u64().is_some());
    // No daemon was started just to ask.
    assert_eq!(cli(&f, &["daemon", "status"])["result"]["running"], false);
    let (r, code) = cli_with_app(&f, &f.root.join("no-such-app"), &["open"]);
    assert_eq!(
        (r["error"]["code"].as_str(), code),
        (Some("app_not_installed"), Some(4))
    );
}

#[test]
fn the_cli_starts_a_daemon_and_stops_it() {
    let f = fixture();
    assert_eq!(cli(&f, &["daemon", "status"])["result"]["running"], false);
    let r = cli(&f, &["part", "create", "p"]);
    assert_eq!(
        (r["ok"].as_bool(), r["warnings"].as_array().unwrap().len()),
        (Some(true), 0)
    );
    let status = cli(&f, &["daemon", "status"])["result"].clone();
    assert_eq!(status["running"], true);
    assert_eq!(status["idle_timeout_s"], 60);
    // The same daemon answers the next command.
    cli(&f, &["part", "list"]);
    assert_eq!(
        cli(&f, &["daemon", "status"])["result"]["pid"],
        status["pid"]
    );
    assert_eq!(cli(&f, &["daemon", "stop"])["result"]["stopped"], true);
    assert_eq!(cli(&f, &["daemon", "status"])["result"]["running"], false);
    assert_eq!(cli(&f, &["daemon", "stop"])["result"]["stopped"], false);
}

#[test]
fn stop_all_stops_every_project() {
    let (a, b) = (fixture(), fixture());
    // Both projects' daemons in one runtime folder.
    let b = Fixture {
        run: a.run.clone(),
        ..b
    };
    cli(&a, &["part", "list"]);
    cli(&b, &["part", "list"]);
    assert_eq!(
        cli(&a, &["daemon", "stop", "--all"])["result"]["stopped"],
        2
    );
    assert_eq!(cli(&b, &["daemon", "status"])["result"]["running"], false);
}

/// #1042: `daemon stop --all` returns, naming a daemon that took the
/// connection but couldn't answer (stopped by SIGSTOP; suspended on
/// Windows), within the answer wait, rather than waiting on it forever.
#[test]
fn stop_all_names_a_daemon_that_cannot_answer() {
    let f = fixture();
    let mut d = f.start(600);
    let pid = d.id();
    pause(pid);
    let t = Instant::now();
    let v = cli(&f, &["daemon", "stop", "--all"]);
    let took = t.elapsed();
    resume(pid);
    assert!(took < Duration::from_secs(25), "{took:?}");
    assert_eq!(v["result"]["stopped"], 1, "{v}");
    assert_eq!(v["result"]["still_running"][0]["answered"], false, "{v}");
    // Running again, it takes the stop it was asked for, or this one.
    cli(&f, &["daemon", "stop", "--all"]);
    assert!(exited(&mut d, Duration::from_secs(30)));
}

#[cfg(unix)]
fn pause(pid: u32) {
    // SAFETY: a signal to the daemon this test started.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGSTOP) }, 0);
}

#[cfg(unix)]
fn resume(pid: u32) {
    // SAFETY: as in `pause`.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGCONT) }, 0);
}

#[cfg(windows)]
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSuspendProcess(process: *mut core::ffi::c_void) -> i32;
    fn NtResumeProcess(process: *mut core::ffi::c_void) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
    fn CloseHandle(h: *mut core::ffi::c_void) -> i32;
}

/// Runs `f` on a handle to process `pid` that may suspend and resume it.
#[cfg(windows)]
fn with_process(pid: u32, f: unsafe extern "system" fn(*mut core::ffi::c_void) -> i32) {
    const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
    // SAFETY: plain Win32 and NT calls on the daemon this test started.
    unsafe {
        let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
        assert!(!h.is_null());
        assert_eq!(f(h), 0);
        CloseHandle(h);
    }
}

#[cfg(windows)]
fn pause(pid: u32) {
    with_process(pid, NtSuspendProcess)
}

#[cfg(windows)]
fn resume(pid: u32) {
    with_process(pid, NtResumeProcess)
}

/// #1028: a daemon asked to shut down while a request holds its lock and
/// never reaches a cancel goes anyway, after its stop wait, saying so in
/// its log.
#[test]
fn a_daemon_asked_to_stop_goes_while_a_request_holds_its_lock() {
    let f = fixture();
    let mut d = f.start_with(600, &[(ryucad::daemon::TEST_HOLD_VAR, "1")]);
    // Ten minutes with the lock, on a connection of its own.
    let holder = f.connect().unwrap();
    let hold = r#"{"jsonrpc":"2.0","id":1,"method":"daemon.hold","params":{"ms":600000}}"#;
    (&holder).write_all(format!("{hold}\n").as_bytes()).unwrap();
    // Time for the hold to take the lock before the stop is asked.
    std::thread::sleep(Duration::from_millis(500));
    let t = Instant::now();
    let v = cli(&f, &["daemon", "stop", "--all"]);
    assert!(t.elapsed() < Duration::from_secs(60), "{:?}", t.elapsed());
    assert_eq!(v["result"]["stopped"], 1, "{v}");
    assert!(v["result"].get("still_running").is_none(), "{v}");
    assert!(exited(&mut d, Duration::from_secs(10)));
    let log = std::fs::read_to_string(f.log()).unwrap();
    assert!(
        log.contains("stopping: asked to shut down; the lock wasn't free"),
        "{log}"
    );
    drop(holder);
}

/// #2588: another request is answered while `branch.list` counts how far
/// a repository's branches are from its head: that is done without the
/// daemon's lock. The daemon counts nothing until the test lets it, so
/// the machine's speed doesn't matter (#2614).
#[test]
fn a_request_is_answered_while_branches_are_counted() {
    let f = fixture();
    let git = |args: &[&str]| {
        let done = ryupdm::git_env::isolated()
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&f.root)
            .status()
            .unwrap();
        assert!(done.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&["branch", "old"]);
    git(&["commit", "-q", "--allow-empty", "-m", "second"]);
    let held = f.run.with_file_name("held");
    std::fs::write(&held, b"").unwrap();
    let hold = held.to_str().unwrap();
    let mut d = f.start_with(600, &[(ryucad::branch::TEST_HOLD_VAR, hold)]);
    let (lister, other) = (f.connect().unwrap(), f.connect().unwrap());
    // The counting is apart only once the project is open.
    ask(&other, &Request::PartList {}).unwrap();
    let listed = std::thread::spawn(move || ask(&lister, &Request::BranchList {}).unwrap());
    let reached = held.with_added_extension("reached");
    f.wait_until(|| reached.exists());
    let (answered, answer) = std::sync::mpsc::channel();
    let asked = std::thread::spawn(move || {
        let _ = answered.send(ask(&other, &Request::PartList {}).is_ok());
        other
    });
    let got = answer.recv_timeout(Duration::from_secs(60));
    // Let go of before anything is said, so that nothing hangs.
    let counted = listed.is_finished();
    std::fs::remove_file(&held).unwrap();
    let (v, other) = (listed.join().unwrap(), asked.join().unwrap());
    assert_eq!(got, Ok(true), "the request waited for the counting");
    assert!(!counted, "the listing didn't wait for its counts");
    let old = &v["branches"][1];
    assert_eq!(old["name"], "old", "{v}");
    assert_eq!((&old["ahead"], &old["behind"]), (&0.into(), &1.into()));
    ask(&other, &Request::DaemonShutdown {}).unwrap();
    assert!(exited(&mut d, Duration::from_secs(10)));
}

/// #2598: another request is answered while `history.log` walks the
/// history for a part's commits: the walk is made without the daemon's
/// lock. The daemon holds the walk until the other request is answered,
/// so nothing here depends on how long a walk takes.
#[test]
fn a_request_is_answered_while_history_is_walked() {
    let f = fixture();
    let git = |args: &[&str]| {
        let st = ryupdm::git_env::isolated()
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&f.root)
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    };
    let hold = f.run.with_file_name("hold");
    std::fs::write(&hold, "").unwrap();
    let held = hold.to_str().unwrap();
    let mut d = f.start_with(600, &[(ryucad::git::TEST_HOLD_VAR, held)]);
    let (reader, other) = (f.connect().unwrap(), f.connect().unwrap());
    // The project is open before the walk starts.
    let part = json!({"part": "p"});
    ask(
        &other,
        &Request::from_rpc("part.create", Some(part)).unwrap(),
    )
    .unwrap();
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "p"]);
    git(&["commit", "-q", "--allow-empty", "-m", "nothing"]);

    let read = std::thread::spawn(move || {
        let req = Request::HistoryLog {
            part: Some("p".into()),
            limit: None,
        };
        ask(&reader, &req).unwrap()
    });
    f.wait_until(|| hold.with_extension("waiting").exists());
    let (tx, rx) = std::sync::mpsc::channel();
    let asked = std::thread::spawn(move || {
        tx.send(ask(&other, &Request::PartList {})).unwrap();
        other
    });
    let answered = rx.recv_timeout(Duration::from_secs(60));
    std::fs::remove_file(&hold).unwrap();
    let v = read.join().unwrap();
    let other = asked.join().unwrap();
    ask(&other, &Request::DaemonShutdown {}).unwrap();
    assert!(exited(&mut d, Duration::from_secs(10)));
    answered.expect("the request waited for the walk").unwrap();
    assert_eq!(v["commits"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["commits"][0]["subject"], "p");
}

/// #1803: a request that runs past the idle timeout is answered, and the
/// daemon stays for the next one. The watcher waited on the lock the
/// request held; once it was free it found the request's start more than
/// the timeout ago and exited before the answer went out, so the client
/// read the end of its socket ("the daemon stopped answering").
#[test]
fn a_request_longer_than_the_idle_timeout_is_answered() {
    let f = fixture();
    let mut d = f.start_with(1, &[(ryucad::daemon::TEST_HOLD_VAR, "1")]);
    for round in 0..3 {
        let conn = f.connect().expect("the daemon still listens");
        // Three seconds with the lock, three times the idle timeout.
        let hold = r#"{"jsonrpc":"2.0","id":1,"method":"daemon.hold","params":{"ms":3000}}"#;
        (&conn).write_all(format!("{hold}\n").as_bytes()).unwrap();
        let mut line = String::new();
        BufReader::new(&conn).read_line(&mut line).unwrap();
        assert!(
            !line.is_empty(),
            "round {round}: no answer, the daemon went"
        );
        assert!(
            d.try_wait().unwrap().is_none(),
            "round {round}: the daemon exited after answering"
        );
    }
    // Idle after the last answer, it still goes: within 30 s, as above,
    // since a loaded box's fsyncs at exit took over 10 s once in 100 runs.
    assert!(exited(&mut d, Duration::from_secs(30)));
}

#[test]
fn a_daemon_of_another_version_is_replaced() {
    let f = fixture();
    let endpoint = f.endpoint();
    let listener = interprocess::local_socket::ListenerOptions::new()
        .name(endpoint.name().unwrap())
        .create_sync()
        .unwrap();
    // An impostor that claims an old version and leaves when asked.
    let impostor = std::thread::spawn(move || {
        for conn in listener.incoming() {
            let conn = conn.unwrap();
            let mut reader = BufReader::new(&conn);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 {
                let req: Value = serde_json::from_str(&line).unwrap();
                let result = match req["method"].as_str().unwrap() {
                    "daemon.status" => serde_json::json!({"version": {"ryucad": "0.0.0"}}),
                    _ => serde_json::json!({"stopping": true}),
                };
                let reply =
                    serde_json::json!({"jsonrpc": "2.0", "id": req["id"], "result": result});
                (&conn).write_all(format!("{reply}\n").as_bytes()).unwrap();
                if req["method"] == "daemon.shutdown" {
                    return;
                }
                line.clear();
            }
        }
    });
    let r = cli(&f, &["part", "list"]);
    impostor.join().unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let status = cli(&f, &["daemon", "status"])["result"].clone();
    assert_eq!(status["version"]["ryucad"], env!("CARGO_PKG_VERSION"));
    cli(&f, &["daemon", "stop"]);
}

/// Another program (the app) starts the daemon from a named `ryucad`,
/// says hello as a human on two connections and hears what agents do.
#[test]
fn another_program_connects_as_a_human() {
    let f = fixture();
    let daemon = ryucad::client::Daemon::at(&cargo_bin("ryucad")).unwrap();
    assert!(ryucad::proto::VersionInfo::current().same_build(&serde_json::json!(daemon.version)));
    let (mut requests, mut notes) = with_env(&f.run, || {
        // SAFETY: under with_env's lock, like the runtime folder.
        unsafe {
            std::env::set_var("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"));
            std::env::set_var("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"));
        };
        (
            daemon.connect(&f.root).unwrap(),
            daemon.connect(&f.root).unwrap(),
        )
    });
    let hello = |conn: &mut ryucad::client::Connection, participant: Option<String>| {
        let req = Request::SessionHello {
            kind: ryucad::live::Kind::Human,
            name: Some("Dana".into()),
            participant,
        };
        conn.call(&req).unwrap().unwrap()["participant"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let me = hello(&mut requests, None);
    assert_eq!(hello(&mut notes, Some(me.clone())), me);
    let (tx, rx) = std::sync::mpsc::channel();
    let (_, sub) = notes
        .subscribe(&["project".into()], move |v| tx.send(v).unwrap())
        .unwrap();
    cli(&f, &["part", "create", "p"]);
    let v = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert_eq!(v["method"], "project.changed");
    assert_eq!(v["params"]["parts"], serde_json::json!(["p"]));
    let list = requests
        .call(&Request::ParticipantList {})
        .unwrap()
        .unwrap();
    assert_eq!(names(&list), ["human:Dana", "agent:agent"]);
    // A window that says hello makes its project the most recent one.
    let recent = cli(&f, &["config", "get", "app.recent_projects"]);
    assert_eq!(recent["result"]["value"][0], serde_json::json!(f.root));
    // Closing both connections ends the human, and the subscription's
    // reader doesn't take it for the daemon going.
    drop((sub, requests));
    f.wait_until(|| names(&cli(&f, &["participants"])["result"]) == ["agent:agent"]);
    assert!(rx.try_recv().is_err());
    // The daemon's going is heard as `None`.
    let mut again = with_env(&f.run, || daemon.connect(&f.root).unwrap());
    hello(&mut again, None);
    let (tx, rx) = std::sync::mpsc::channel();
    let (_, _sub) = again.subscribe(&[], move |v| tx.send(v).unwrap()).unwrap();
    cli(&f, &["daemon", "stop"]);
    let t = Instant::now();
    while rx.recv_timeout(Duration::from_secs(10)).unwrap().is_some() {
        assert!(t.elapsed() < Duration::from_secs(10));
    }
}

/// A program handed the project through a link (macOS's `/var` is
/// `/private/var`) starts the daemon and reaches it: the daemon binds at
/// its canonical root, and the client must look there too, not wait out
/// its start on a socket nobody binds (#229).
#[cfg(unix)]
#[test]
fn a_project_reached_through_a_link_finds_its_daemon() {
    let f = fixture();
    let link = f.run.with_file_name("link");
    std::os::unix::fs::symlink(&f.root, &link).unwrap();
    let daemon = ryucad::client::Daemon::at(&cargo_bin("ryucad")).unwrap();
    let t = Instant::now();
    let mut conn = with_env(&f.run, || {
        // SAFETY: under with_env's lock, like the runtime folder.
        unsafe {
            std::env::set_var("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"));
            std::env::set_var("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"));
        };
        daemon.connect(&link).unwrap()
    });
    assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
    let status = conn
        .call(&Request::DaemonStatus { timings: false })
        .unwrap()
        .unwrap();
    assert_eq!(status["root"], serde_json::json!(f.root));
    // The CLI, run in the canonical folder, finds the same daemon.
    let again = cli(&f, &["daemon", "status"]);
    assert_eq!(again["result"]["pid"], status["pid"], "{again}");
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn without_a_daemon_the_cli_still_answers() {
    let f = fixture();
    // A runtime folder that can't be created: no daemon is possible.
    let blocked = Fixture {
        run: f.root.join("ryucad.json").join("run"),
        ..fixture()
    };
    let r = cli(&blocked, &["part", "list"]);
    assert_eq!(r["ok"], true);
    assert!(
        r["warnings"][0]
            .as_str()
            .unwrap()
            .contains("ran in process"),
        "{r}"
    );
    // --no-daemon never tries.
    let r = cli(&f, &["--no-daemon", "part", "list"]);
    assert_eq!(r["warnings"], serde_json::json!([]));
    assert_eq!(cli(&f, &["daemon", "status"])["result"]["running"], false);
}

/// The names of the attached participants, in ID order.
fn names(v: &Value) -> Vec<String> {
    v["participants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            format!(
                "{}:{}",
                p["kind"].as_str().unwrap(),
                p["name"].as_str().unwrap()
            )
        })
        .collect()
}

#[test]
fn participants_come_and_go() {
    let f = fixture();
    let r = cli(&f, &["participants"]);
    assert_eq!(names(&r["result"]), ["agent:agent"]);
    // An agent named with --as is a second participant; the first persists
    // between CLI calls.
    let r = cli(&f, &["--as", "reviewer", "participants"]);
    assert_eq!(names(&r["result"]), ["agent:agent", "agent:reviewer"]);
    // A human is attached while its connection is open.
    let conn = f.connect().unwrap();
    let hello = Request::SessionHello {
        kind: ryucad::live::Kind::Human,
        name: Some("Dana".into()),
        participant: None,
    };
    let me = ask(&conn, &hello).unwrap()["participant"].clone();
    let r = cli(&f, &["participants"]);
    assert_eq!(
        names(&r["result"]),
        ["agent:agent", "agent:reviewer", "human:Dana"]
    );
    assert_eq!(r["result"]["participants"][2]["id"], me);
    drop(conn);
    f.wait_until(|| names(&cli(&f, &["participants"])["result"]).len() == 2);
    let r = cli(&f, &["--as", " ", "participants"]);
    assert_eq!(r["error"]["code"], "invalid_param");
    // In process, nobody is attached.
    let r = cli(&f, &["--no-daemon", "participants"]);
    assert_eq!(r["result"], serde_json::json!({"participants": []}));
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn an_agent_selects_through_the_cli() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    cli(
        &f,
        &[
            "feature", "add", "p", "box", "--id", "b", "--param", "x=1", "--param", "y=1",
            "--param", "z=1",
        ],
    );
    let body = cli(&f, &["inspect", "p", "b"])["result"]["bodies"][0].clone();
    let face = format!("p/b/{}", body["faces"][0]["name"].as_str().unwrap());
    let edge = format!("p/b/{}", body["edges"][0]["name"].as_str().unwrap());
    let r = cli(&f, &["select", &face]);
    assert_eq!(r["result"]["selection"], serde_json::json!([face]));
    let me = r["result"]["participant"].as_str().unwrap().to_owned();
    let r = cli(&f, &["select", "--add", &edge]);
    assert_eq!(r["result"]["selection"], serde_json::json!([face, edge]));
    // The selection outlives the CLI call; nobody human is attached.
    let r = cli(&f, &["selection", "--of", &me]);
    assert_eq!(r["result"]["selection"], serde_json::json!([face, edge]));
    let r = cli(&f, &["selection"]);
    assert_eq!(r["result"]["participant"], Value::Null);
    let r = cli(&f, &["select", "--clear"]);
    assert_eq!(r["result"]["selection"], serde_json::json!([]));
    let r = cli(&f, &["--no-daemon", "select", &face]);
    assert_eq!(r["error"]["code"], "no_live_session");
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn camera_highlight_and_status_through_the_cli() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    cli(
        &f,
        &[
            "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=5",
        ],
    );
    let body = cli(&f, &["inspect", "p", "s"])["result"]["bodies"][0].clone();
    let face = format!("p/s/{}", body["faces"][0]["name"].as_str().unwrap());
    let r = cli(
        &f,
        &[
            "camera", "--eye", "0,-100,0", "--target", "0,0,0", "--up", "0,0,1", "--ortho", "50",
        ],
    );
    assert_eq!(
        r["result"]["camera"]["eye"],
        serde_json::json!([0.0, -0.1, 0.0])
    );
    let me = r["result"]["participant"].as_str().unwrap().to_owned();
    let r = cli(&f, &["camera", "--of", &me]);
    assert_eq!(
        r["result"]["camera"]["projection"],
        serde_json::json!({"orthographic": {"height": 0.05}})
    );
    let r = cli(
        &f,
        &["highlight", &face, "--style", "changed", "--label", "grew"],
    );
    assert_eq!(r["result"]["highlights"][0]["style"], "changed");
    let r = cli(&f, &["status", "checking the sphere", "--entity", &face]);
    assert_eq!(r["result"]["status"]["text"], "checking the sphere");
    let p = cli(&f, &["participants"])["result"]["participants"][0].clone();
    assert_eq!(p["highlights"][0]["label"], "grew");
    let r = cli(&f, &["highlight", "--clear"]);
    assert_eq!(r["result"]["highlights"], serde_json::json!([]));
    let r = cli(&f, &["highlight", &face, "--style", "loud"]);
    assert_eq!(r["error"]["code"], "usage");
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn an_agent_puts_the_watching_human_into_a_compare() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    let git = |args: &[&str]| {
        let st = ryupdm::git_env::isolated()
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&f.root)
            .output()
            .unwrap();
        assert!(st.status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "start"]);
    let w = Watch::new(&f, &["participants"]);
    let r = cli(&f, &["compare", "HEAD"]);
    assert_eq!(r["result"]["participant"], w.me.as_str(), "{r}");
    let p = w.next("participant.changed");
    assert_eq!(
        p["participant"]["compare"],
        serde_json::json!({"rev": "HEAD"})
    );
    let r = cli(&f, &["compare"]);
    assert_eq!(r["result"]["compare"]["rev"], "HEAD");
    assert_eq!(r["result"]["compare"]["commit"].as_str().unwrap().len(), 40);
    let r = cli(&f, &["compare", "nowhere"]);
    assert_eq!(r["error"]["code"], "rev_not_found");
    let r = cli(&f, &["compare", "HEAD", "--off"]);
    assert_eq!(r["error"]["code"], "usage");
    let r = cli(&f, &["compare", "--off"]);
    assert_eq!(r["result"]["compare"], Value::Null);
    let p = w.next("participant.changed");
    assert_eq!(p["participant"]["compare"], Value::Null);
    let r = cli(&f, &["--no-daemon", "compare", "HEAD"]);
    assert_eq!(r["error"]["code"], "no_live_session");
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn an_agent_hides_and_shows_what_the_human_sees() {
    let f = fixture();
    cli(&f, &["part", "create", "bolt"]);
    cli(
        &f,
        &[
            "feature",
            "add",
            "bolt",
            "cylinder",
            "--id",
            "shank",
            "--param",
            "radius=2",
            "--param",
            "height=10",
        ],
    );
    cli(&f, &["part", "create", "pair", "--assembly"]);
    for (id, x) in [("a", "0"), ("b", "20")] {
        let origin = format!("{x},0,0");
        cli(
            &f,
            &[
                "feature", "add", "pair", "instance", "--id", id, "--of", "bolt", "--origin",
                &origin,
            ],
        );
    }
    let w = Watch::new(&f, &["participants"]);
    let r = cli(&f, &["hide", "pair/a"]);
    assert_eq!(r["result"]["participant"], w.me.as_str(), "{r}");
    assert_eq!(r["result"]["hidden"], serde_json::json!(["pair/a"]));
    let p = w.next("participant.changed");
    assert_eq!(p["participant"]["hidden"], serde_json::json!(["pair/a"]));
    let r = cli(&f, &["isolate", "pair/a"]);
    assert_eq!(r["result"]["hidden"], serde_json::json!(["pair/b"]));
    let r = cli(&f, &["show", "--all"]);
    assert_eq!(r["result"]["hidden"], serde_json::json!([]));
    let r = cli(&f, &["hide", "pair/c"]);
    assert_eq!(r["error"]["code"], "not_found");
    let r = cli(&f, &["show"]);
    assert_eq!(r["error"]["code"], "usage");
    let r = cli(&f, &["--no-daemon", "hide", "pair/a"]);
    assert_eq!(r["error"]["code"], "no_live_session");
    // X-ray, and one part see-through (design 1838).
    let told = |key: &str, want: &Value| {
        while w.next("participant.changed")["participant"][key] != *want {}
    };
    let r = cli(&f, &["xray", "on"]);
    assert_eq!(r["result"]["participant"], w.me.as_str(), "{r}");
    assert_eq!(r["result"]["xray"], true);
    told("xray", &serde_json::json!(true));
    let r = cli(&f, &["see-through", "pair"]);
    let both = serde_json::json!(["pair/a", "pair/b"]);
    assert_eq!(r["result"]["see_through"], both, "{r}");
    told("see_through", &both);
    let r = cli(&f, &["see-through", "--solid", "pair/a"]);
    assert_eq!(r["result"]["see_through"], serde_json::json!(["pair/b"]));
    let r = cli(&f, &["see-through", "--all-solid", "pair/a"]);
    assert_eq!(r["result"]["see_through"], serde_json::json!(["pair/a"]));
    let r = cli(&f, &["xray", "off"]);
    assert_eq!(r["result"]["xray"], false);
    assert_eq!(r["result"]["see_through"], serde_json::json!(["pair/a"]));
    let r = cli(&f, &["see-through"]);
    assert_eq!(r["error"]["code"], "usage");
    let r = cli(&f, &["--no-daemon", "xray", "on"]);
    assert_eq!(r["error"]["code"], "no_live_session");
    // Nobody's undo holds it.
    let log = cli(&f, &["activity"]);
    assert_eq!(log["ok"], true, "{log}");
    assert!(!log.to_string().contains("xray"), "{log}");
    // A render can leave things out without anyone's window.
    let out = f.run.with_file_name("hidden.png");
    let out = out.to_str().unwrap();
    let r = cli(
        &f,
        &[
            "--no-daemon",
            "render",
            "pair",
            "--hidden",
            "pair/b",
            "--out",
            out,
        ],
    );
    assert_eq!(r["ok"], true, "{r}");
    // `--hidden ''` leaves nothing out, whatever a window hides.
    let r = cli(
        &f,
        &[
            "--no-daemon",
            "render",
            "pair",
            "--hidden",
            "",
            "--out",
            out,
        ],
    );
    assert_eq!(r["ok"], true, "{r}");
    cli(&f, &["daemon", "stop"]);
}

/// A human attached and subscribed: notifications arrive on `rx`.
struct Watch {
    me: String,
    rx: std::sync::mpsc::Receiver<Value>,
}

impl Watch {
    fn new(f: &Fixture, topics: &[&str]) -> Watch {
        let mut reader = BufReader::new(f.connect().unwrap());
        let mut call = |req: &Request| {
            let mut w = reader.get_ref();
            w.write_all(format!("{}\n", rpc_request(1, req)).as_bytes())
                .unwrap();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            parse_rpc_response(&line).unwrap()
        };
        let hello = Request::SessionHello {
            kind: ryucad::live::Kind::Human,
            name: Some("watcher".into()),
            participant: None,
        };
        let me = call(&hello)["participant"].as_str().unwrap().to_owned();
        let r = call(&Request::Subscribe {
            topics: topics.iter().map(|t| t.to_string()).collect(),
        });
        let ids = r["session"]["participants"].as_array().unwrap();
        assert!(ids.iter().any(|p| p["id"] == me.as_str()));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                if tx.send(serde_json::from_str(&line).unwrap()).is_err() {
                    return;
                }
                line.clear();
            }
        });
        Watch { me, rx }
    }

    /// The next notification with `method`, skipping others.
    fn next(&self, method: &str) -> Value {
        let t = Instant::now();
        loop {
            let left = Duration::from_secs(10).saturating_sub(t.elapsed());
            let v = self
                .rx
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("no {method} notification"));
            assert_eq!(v["jsonrpc"], "2.0");
            assert!(v.get("id").is_none(), "a notification has no id: {v}");
            if v["method"] == method {
                return v["params"].clone();
            }
        }
    }
}

#[test]
fn open_brings_attached_windows_forward() {
    let f = fixture();
    cli(&f, &["participants"]);
    // A window that only watches the model still hears it is wanted.
    let w = Watch::new(&f, &["model"]);
    let missing = f.root.join("no-such-app");
    let (r, _) = cli_with_app(&f, &missing, &["open"]);
    assert_eq!(r["result"]["opened"], "existing", "{r}");
    assert_eq!(r["result"]["asked"], serde_json::json!([w.me]));
    assert_eq!(w.next("app.open"), serde_json::json!({}));
    // Asking for an agent's window is refused.
    let list = cli(&f, &["participants"]);
    let agent = list["result"]["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["kind"] == "agent")
        .unwrap()["id"]
        .clone();
    let conn = f.connect().unwrap();
    let e = ask(
        &conn,
        &Request::AppOpen {
            participant: Some(agent.as_str().unwrap().into()),
        },
    )
    .unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::InvalidParam);
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn watchers_see_participants_change() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    cli(
        &f,
        &[
            "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=5",
        ],
    );
    let body = cli(&f, &["inspect", "p", "s"])["result"]["bodies"][0].clone();
    let face = format!("p/s/{}", body["faces"][0]["name"].as_str().unwrap());
    let w = Watch::new(&f, &["participants"]);
    cli(&f, &["--as", "fitter", "select", &face]);
    // The agent arrives, then selects.
    loop {
        let p = w.next("participant.changed");
        if p["participant"]["selection"] == serde_json::json!([face]) {
            assert_eq!(p["participant"]["name"], "fitter");
            break;
        }
    }
    // Another human comes and goes.
    let other = f.connect().unwrap();
    let hello = Request::SessionHello {
        kind: ryucad::live::Kind::Human,
        name: Some("other".into()),
        participant: None,
    };
    let id = ask(&other, &hello).unwrap()["participant"].clone();
    let p = w.next("participant.changed");
    assert_eq!(p["participant"]["id"], id);
    drop(other);
    let p = w.next("participant.changed");
    assert_eq!(
        p,
        serde_json::json!({"participant": {"id": id}, "left": true})
    );
    assert!(!w.me.is_empty());
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn subscribing_needs_a_hello() {
    let f = fixture();
    let mut child = f.start(60);
    let conn = f.connect().unwrap();
    let e = ask(&conn, &Request::Subscribe { topics: vec![] }).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::Usage);
    ask(&conn, &Request::DaemonShutdown {}).unwrap();
    assert!(exited(&mut child, Duration::from_secs(10)));
}

#[test]
fn watchers_see_the_model_change_however_it_changes() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    let w = Watch::new(&f, &["model"]);
    // Through the daemon.
    cli(
        &f,
        &[
            "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=5",
        ],
    );
    let m = w.next("model.changed");
    assert_eq!(m["parts"][0]["features"][0]["id"], "s");
    let first = m["parts"][0]["features"][0]["hash"].clone();
    // Behind its back: another process with no daemon.
    let r = cli(
        &f,
        &[
            "--no-daemon",
            "feature",
            "edit",
            "p",
            "s",
            "--param",
            "radius=6",
        ],
    );
    assert_eq!(r["ok"], true);
    let m = w.next("model.changed");
    let second = m["parts"][0]["features"][0]["hash"].clone();
    assert_ne!(second, first);
    // An editor saving the same content changes nothing; a real edit does.
    // These save as ryucad does, renaming a finished file into place: one
    // that writes in place can be caught half-written, and the daemon then
    // rightly reports the feature broken until the write ends.
    let path = f.root.join("parts/p/features/s.json");
    let text = std::fs::read_to_string(&path).unwrap();
    write_atomic(&path, &text).unwrap();
    write_atomic(&path, text.replace("6 mm", "7 mm")).unwrap();
    let m = w.next("model.changed");
    assert_eq!(m["parts"][0]["failed"], 0);
    assert_ne!(m["parts"][0]["features"][0]["hash"], second);
    cli(&f, &["daemon", "stop"]);
}

/// #2366: while the manifest is half written every request is refused, a
/// second as the first, never answered from the project before it; a part
/// changed meanwhile is told to watchers once the manifest reads again,
/// with nobody asking. A half-written feature fails alone, as it did.
#[test]
fn a_half_written_manifest_refuses_every_request_until_it_reads() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    let add = ["feature", "add", "p", "sphere", "--id", "s", "--param"];
    cli(&f, &[&add[..], &["radius=5"]].concat());
    let w = Watch::new(&f, &["model"]);
    let manifest = f.root.join("ryucad.json");
    let feature = f.root.join("parts/p/features/s.json");
    let (whole, sphere) = (
        std::fs::read_to_string(&manifest).unwrap(),
        std::fs::read_to_string(&feature).unwrap(),
    );
    let conn = f.connect().unwrap();
    let rebuild = || Request::from_rpc("rebuild", None).unwrap();
    let hash = |v: &Value| v["parts"][0]["features"][0]["hash"].clone();
    let before = hash(&ask(&conn, &rebuild()).unwrap());

    write_atomic(&manifest, &whole[..whole.len() / 2]).unwrap();
    write_atomic(&feature, sphere.replace("5 mm", "6 mm")).unwrap();
    for _ in 0..3 {
        let e = ask(&conn, &rebuild()).unwrap_err();
        assert_eq!(e.code, ryucad::error::Code::InvalidJson, "{e}");
    }
    write_atomic(&manifest, &whole).unwrap();
    let told = w.next("model.changed");
    assert_ne!(hash(&told), before);
    assert_eq!(hash(&ask(&conn, &rebuild()).unwrap()), hash(&told));

    write_atomic(&feature, &sphere[..sphere.len() / 2]).unwrap();
    for _ in 0..2 {
        let e = ask(&conn, &rebuild()).unwrap_err();
        assert_eq!(e.code, ryucad::error::Code::RebuildFailed, "{e}");
        let failed = &e.details["parts"][0]["features"][0];
        assert_eq!(failed["error"]["code"], "invalid_json", "{failed}");
    }
    write_atomic(&feature, &sphere).unwrap();
    assert_eq!(hash(&ask(&conn, &rebuild()).unwrap()), before);
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn an_agent_waits_for_the_human_to_select() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    cli(
        &f,
        &[
            "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=5",
        ],
    );
    let body = cli(&f, &["inspect", "p", "s"])["result"]["bodies"][0].clone();
    let face = format!("p/s/{}", body["faces"][0]["name"].as_str().unwrap());
    // The human arrives first, so what the agent waits for is only what
    // they select.
    let human = f.connect().unwrap();
    let hello = Request::SessionHello {
        kind: ryucad::live::Kind::Human,
        name: Some("Dana".into()),
        participant: None,
    };
    ask(&human, &hello).unwrap();
    let waiter = {
        let (root, run) = (f.root.clone(), f.run.clone());
        std::thread::spawn(move || {
            let out = Command::new(cargo_bin("ryucad"))
                .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
                .args([
                    "watch",
                    "--topic",
                    "participants",
                    "--count",
                    "2",
                    "--timeout",
                    "120",
                ])
                .current_dir(&root)
                .env(RUNTIME_DIR_VAR, &run)
                .env("RYUCAD_CONFIG_DIR", run.with_file_name("config"))
                .env("RYUCAD_CACHE_DIR", run.with_file_name("cache"))
                .output()
                .unwrap();
            serde_json::from_slice::<Value>(&out.stdout).unwrap()
        })
    };
    // Nothing says when the watcher has subscribed, so the human selects
    // the face and then nothing until it has heard two changes: any two in
    // a row include the face. (A sleep before selecting once was a guess a
    // busy machine broke.)
    let select = |entities: Vec<String>| {
        let req = Request::SelectionSet {
            entities,
            mode: ryucad::live::SelectMode::Replace,
        };
        ask(&human, &req).unwrap();
    };
    while !waiter.is_finished() {
        select(vec![face.clone()]);
        select(Vec::new());
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = waiter.join().unwrap();
    assert_eq!(r["result"]["timed_out"], false, "{r}");
    let n = r["result"]["notifications"].as_array().unwrap();
    assert!(
        n.iter().all(|n| n["method"] == "participant.changed"),
        "{r}"
    );
    assert!(
        n.iter()
            .any(|n| n["params"]["participant"]["selection"] == serde_json::json!([face])),
        "{r}"
    );
    // Nothing happens: the watch times out with what it has.
    let r = cli(&f, &["watch", "--topic", "model", "--timeout", "1"]);
    assert_eq!(
        r["result"],
        serde_json::json!({"notifications": [], "timed_out": true})
    );
    let r = cli(&f, &["--no-daemon", "watch"]);
    assert_eq!(r["error"]["code"], "no_live_session");
    drop(human);
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn an_agent_frames_a_face_for_the_human() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    cli(
        &f,
        &[
            "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10",
            "--param", "z=10",
        ],
    );
    let body = cli(&f, &["inspect", "p", "b"])["result"]["bodies"][0].clone();
    let face = format!("p/b/{}", body["faces"][0]["name"].as_str().unwrap());
    let r = cli(&f, &["camera", "--view", "iso"]);
    // At the cube: near its middle, moved a little so that the near
    // corner, which looks bigger, is framed as the far ones are.
    let c = &r["result"]["camera"];
    for k in 0..3 {
        let t = c["target"][k].as_f64().unwrap();
        assert!((t - 0.005).abs() < 0.001, "{c}");
    }
    let r = cli(&f, &["camera", "--fit", &face]);
    assert_eq!(r["ok"], true, "{r}");
    // Neither a standard view nor one saved with the part.
    let r = cli(&f, &["camera", "--view", "sideways"]);
    assert_eq!(r["error"]["code"], "view_not_found");
    cli(&f, &["daemon", "stop"]);
}

#[test]
fn render_what_a_participant_sees() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    cli(
        &f,
        &[
            "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10",
            "--param", "z=10",
        ],
    );
    let body = cli(&f, &["inspect", "p", "b"])["result"]["bodies"][0].clone();
    let face = format!("p/b/{}", body["faces"][0]["name"].as_str().unwrap());
    let me = cli(&f, &["camera", "--view", "front"])["result"]["participant"].clone();
    cli(&f, &["highlight", &face, "--style", "pending"]);
    let out = f.root.join("seen.png");
    let r = cli(
        &f,
        &[
            "render",
            "--of",
            me.as_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--size",
            "120x90",
        ],
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(
        r["result"]["camera"]["up"],
        serde_json::json!([0.0, 0.0, 1.0])
    );
    let bytes = std::fs::read(&out).unwrap();
    let mut rd = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; rd.output_buffer_size().unwrap()];
    rd.next_frame(&mut buf).unwrap();
    // The agent's pending highlight is amber.
    assert!(
        buf.chunks(4)
            .any(|px| px[0] > 200 && px[1] > 120 && px[2] < 110)
    );
    let r = cli(
        &f,
        &[
            "--no-daemon",
            "render",
            "--of",
            "p-00000001",
            "--out",
            "x.png",
        ],
    );
    assert_eq!(r["error"]["code"], "no_live_session");
    cli(&f, &["daemon", "stop"]);
}

/// The CLI and the app find one daemon whatever `$TMPDIR` each was given
/// (agent sessions, sudo and launchd jobs set their own).
#[cfg(unix)]
#[test]
fn the_runtime_folder_doesnt_follow_tmpdir() {
    let f = fixture();
    // Short, so a socket under either would fit.
    let tmps = [(); 2].map(|()| tempfile::tempdir_in("/tmp").unwrap());
    let cli = |tmp: usize, args: &[&str]| -> Value {
        let tmp = tmps[tmp].path();
        let out = Command::new(cargo_bin("ryucad"))
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(args)
            .current_dir(&f.root)
            .env_remove(RUNTIME_DIR_VAR)
            .env_remove("XDG_RUNTIME_DIR")
            .env("TMPDIR", tmp)
            .env("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"))
            .env("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"))
            .env("RYUCAD_IDLE_TIMEOUT", "30")
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let r = cli(0, &["part", "list"]);
    assert_eq!(r["warnings"], serde_json::json!([]), "{r}");
    let status = cli(1, &["daemon", "status"]);
    let stop = cli(0, &["daemon", "stop"]);
    assert_eq!(status["result"]["running"], true, "{status}");
    assert_eq!(stop["ok"], true, "{stop}");
}

/// A new daemon answers the request after its own write from the files
/// after it (issue #263: on macOS, 4 of 40 answers came one write behind).
#[test]
fn a_new_daemon_sees_its_own_writes() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    let b = cli(
        &f,
        &[
            "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10",
            "--param", "z=10",
        ],
    );
    assert_eq!(b["ok"], true, "{b}");
    let ids = |f: &Fixture| -> Vec<String> {
        cli(f, &["feature", "list", "p"])["result"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let mut stale = Vec::new();
    for i in 0..20 {
        cli(&f, &["daemon", "stop"]);
        let r = cli(
            &f,
            &[
                "feature", "add", "p", "cylinder", "--id", "c", "--param", "radius=2", "--param",
                "height=3",
            ],
        );
        assert_eq!(r["ok"], true, "{r}");
        let a = ids(&f);
        cli(&f, &["feature", "delete", "p", "c"]);
        let b = ids(&f);
        if a != ["b", "c"] {
            stale.push(format!("{i}: after add {a:?}"));
        }
        if b != ["b"] {
            stale.push(format!("{i}: after delete {b:?}"));
        }
    }
    cli(&f, &["daemon", "stop"]);
    assert!(stale.is_empty(), "stale answers: {stale:?}");
}

/// A client of an earlier build whose binary was upgraded under it (an app
/// window left open across an install) leaves the new build's daemon
/// running and says so, where it stopped it on every retry (issue #274).
#[test]
fn a_client_of_an_upgraded_binary_leaves_the_new_daemon_alone() {
    let f = fixture();
    assert_eq!(cli(&f, &["part", "list"])["ok"], true);
    let status = cli(&f, &["daemon", "status"]);
    let pid = status["result"]["pid"].clone();
    assert!(pid.is_u64(), "{status}");
    let old = ryucad::client::Daemon {
        exe: cargo_bin("ryucad"),
        version: ryucad::proto::VersionInfo {
            ryucad: "0.0.0-before".into(),
            ..ryucad::proto::VersionInfo::current()
        },
    };
    for _ in 0..3 {
        let Err(e) = with_env(&f.run, || old.connect(&f.root)) else {
            panic!("an old client connected to the new daemon");
        };
        assert_eq!(e.code, ryucad::error::Code::Daemon);
        assert!(e.message.contains("upgraded"), "{}", e.message);
        assert_eq!(e.details["upgraded"], true);
    }
    assert_eq!(cli(&f, &["daemon", "status"])["result"]["pid"], pid);
    cli(&f, &["daemon", "stop"]);
}

/// A daemon answers a write before syncing it, syncs it on its own
/// thread, and syncs everything before it stops (issue #270).
#[test]
fn a_daemon_syncs_its_writes_behind_the_answer() {
    let f = fixture();
    assert_eq!(cli(&f, &["part", "create", "p"])["ok"], true);
    let t = Instant::now();
    loop {
        let s = cli(&f, &["daemon", "status"])["result"].clone();
        assert!(s["unsynced"].is_u64(), "{s}");
        if s["unsynced"] == 0 {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "still unsynced: {s}");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(cli(&f, &["daemon", "stop"])["result"]["stopped"], true);
    assert!(f.root.join("parts/p/part.json").is_file());
}

#[test]
fn a_human_writes_only_in_the_mode_that_allows_it() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    let conn = f.connect().unwrap();
    let me = ask(
        &conn,
        &Request::SessionHello {
            kind: ryucad::live::Kind::Human,
            name: Some("Dana".into()),
            participant: None,
        },
    )
    .unwrap()["participant"]
        .clone();
    let add = Request::from_rpc(
        "feature.add",
        Some(serde_json::json!(
        {"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 1, "z": 1}})),
    )
    .unwrap();
    let e = ask(&conn, &add).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::ParticipantMode);
    let r = cli(&f, &["participants"]);
    let dana = r["result"]["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == me)
        .unwrap()
        .clone();
    assert_eq!(dana["mode"], "view");
    ask(
        &conn,
        &Request::ParticipantMode {
            mode: ryucad::live::Mode::Edit,
        },
    )
    .unwrap();
    ask(&conn, &add).unwrap();
    // Gone and back: a new connection starts in View again.
    drop(conn);
    f.wait_until(|| {
        cli(&f, &["participants"])["result"]["participants"]
            .as_array()
            .unwrap()
            .len()
            == 1
    });
    let conn = f.connect().unwrap();
    ask(
        &conn,
        &Request::SessionHello {
            kind: ryucad::live::Kind::Human,
            name: Some("Dana".into()),
            participant: None,
        },
    )
    .unwrap();
    let edit = Request::from_rpc(
        "feature.edit",
        Some(serde_json::json!(
        {"part": "p", "id": "b", "params": {"x": 2}})),
    )
    .unwrap();
    assert_eq!(
        ask(&conn, &edit).unwrap_err().code,
        ryucad::error::Code::ParticipantMode
    );
    cli(&f, &["daemon", "stop"]);
}

/// `daemon status --timings` says what the daemon spent by method
/// (#849); without the flag the answer has no timings.
#[test]
fn daemon_status_reports_timings_when_asked() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    cli(
        &f,
        &[
            "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=5",
        ],
    );
    let plain = cli(&f, &["daemon", "status"]);
    assert!(plain["result"].get("timings").is_none(), "{plain}");
    // `daemon status` never waits for the session (#981), so a busy one
    // answers without timings: asked again until they're there (#1238).
    let start = std::time::Instant::now();
    let v = loop {
        let v = cli(&f, &["daemon", "status", "--timings"]);
        if v["result"]["timings"].is_object() {
            break v;
        }
        assert!(start.elapsed().as_secs() < 10, "never any timings: {v}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let m = &v["result"]["timings"]["methods"];
    assert_eq!(m["feature.add"]["count"], 1, "{v}");
    assert!(m["feature.add"]["held_ms"].as_f64().unwrap() > 0.0, "{v}");
    assert!(m["feature.add"]["wait_ms"].is_number(), "{v}");
    // Nobody watched: the request noted the state itself.
    assert_eq!(m["feature.add"]["publishes"], 1, "{v}");
    cli(&f, &["daemon", "stop"]);
}

impl Watch {
    /// Every notification until none comes for `quiet`.
    fn all(&self, quiet: Duration) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(v) = self.rx.recv_timeout(quiet) {
            out.push(v);
        }
        out
    }
}

/// `calls` through one `ryucad session --stdio`; their answers.
fn stdio(f: &Fixture, calls: &[Value]) -> Vec<Value> {
    let mut child = Command::new(cargo_bin("ryucad"))
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["session", "--stdio"])
        .current_dir(&f.root)
        .env(RUNTIME_DIR_VAR, &f.run)
        .env("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"))
        .env("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"))
        .env("RYUCAD_IDLE_TIMEOUT", "60")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut answers = Vec::new();
    for (i, c) in calls.iter().enumerate() {
        let line = serde_json::json!({"jsonrpc": "2.0", "id": i,
                                      "method": c["method"], "params": c["params"]});
        writeln!(stdin, "{line}").unwrap();
        let mut a = String::new();
        out.read_line(&mut a).unwrap();
        answers.push(serde_json::from_str(&a).unwrap());
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
    answers
}

/// A script's burst of writes is told to a watcher in a few
/// `model.changed`, the last naming every feature; each write still has its
/// own `activity.appended` (#849). With `daemon.publish_quiet_ms` at 3 s
/// and `publish_max_ms` at a minute, only a stall of 3 s between writes, or
/// a minute's burst, adds to the two a burst has: the first, published at
/// once (#960), and the last. So a busy machine's slow writes don't
/// (#2309): at the default 150 ms, each of them was a change of its own.
#[test]
fn a_burst_of_writes_is_told_in_a_few_notifications() {
    let f = fixture();
    cli(&f, &["part", "create", "p"]);
    cli(&f, &["config", "set", "daemon.publish_quiet_ms", "3000"]);
    cli(&f, &["config", "set", "daemon.publish_max_ms", "60000"]);
    let w = Watch::new(&f, &["model", "activity"]);
    let calls: Vec<Value> = (0..40)
        .map(|i| {
            serde_json::json!({"method": "feature.add", "params":
            {"part": "p", "id": format!("s{i:02}"), "type": "sphere",
             "params": {"radius": 1 + i % 5},
             "placement": {"origin": [i * 10, 0, 0]}}})
        })
        .collect();
    let t = Instant::now();
    let answers = stdio(&f, &calls);
    let secs = t.elapsed().as_secs();
    assert!(
        answers.iter().all(|a| a.get("result").is_some()),
        "{answers:?}"
    );
    // Until one names every feature, then what else comes.
    let mut notes = Vec::new();
    loop {
        let v =
            w.rx.recv_timeout(Duration::from_secs(60))
                .expect("the burst's last change");
        let whole = v["method"] == "model.changed"
            && v["params"]["parts"][0]["features"]
                .as_array()
                .is_some_and(|fs| fs.len() == 40);
        notes.push(v);
        if whole {
            break;
        }
    }
    notes.extend(w.all(Duration::from_secs(4)));
    let of = |m: &str| {
        notes
            .iter()
            .filter(|v| v["method"] == m)
            .collect::<Vec<_>>()
    };
    assert_eq!(of("activity.appended").len(), 40);
    let changed = of("model.changed");
    assert!(!changed.is_empty());
    // The first and the last; two for each stall of 3 s (what was held is
    // published, and the next change is a lone one); one a whole minute.
    let most = 2 + 2 * (secs / 3) + secs / 60;
    assert!(
        changed.len() as u64 <= most,
        "{} in {secs} s, at most {most}",
        changed.len()
    );
    let last = &changed.last().unwrap()["params"]["parts"][0];
    assert_eq!(last["features"].as_array().unwrap().len(), 40, "{last}");
    cli(&f, &["daemon", "stop"]);
}

/// A daemon's render of a parent after a batch that deletes and re-adds a
/// part's feature inside a sub-assembly draws what a fresh process draws
/// (#1457's probe: no window attached, so nothing is hidden).
#[test]
fn a_daemon_render_after_a_sub_assembly_batch_matches_a_fresh_one() {
    let f = fixture();
    cli(&f, &["part", "create", "bolt"]);
    cli(
        &f,
        &[
            "feature",
            "add",
            "bolt",
            "cylinder",
            "--id",
            "shank",
            "--param",
            "radius=2",
            "--param",
            "height=10",
        ],
    );
    cli(&f, &["part", "create", "sub", "--assembly"]);
    for (id, x) in [("a", "0"), ("b", "20")] {
        let origin = format!("{x},0,0");
        cli(
            &f,
            &[
                "feature", "add", "sub", "instance", "--id", id, "--of", "bolt", "--origin",
                &origin,
            ],
        );
    }
    cli(&f, &["part", "create", "top", "--assembly"]);
    cli(
        &f,
        &[
            "feature", "add", "top", "instance", "--id", "ch", "--of", "sub", "--fixed",
        ],
    );
    let warm = f.run.with_file_name("warm.png");
    let r = cli(&f, &["render", "top", "--out", warm.to_str().unwrap()]);
    assert_eq!(r["ok"], true, "{r}");
    let ops = f.run.with_file_name("ops.json");
    std::fs::write(
        &ops,
        r#"{"ops": [
        {"method": "feature.delete", "params": {"part": "bolt", "id": "shank"}},
        {"method": "feature.add", "params": {"part": "bolt", "type": "cylinder", "id": "shank",
                                             "params": {"radius": 2, "height": 30}}}
    ]}"#,
    )
    .unwrap();
    let r = cli(&f, &["batch", ops.to_str().unwrap()]);
    assert_eq!(r["ok"], true, "{r}");
    cli(&f, &["assembly", "solve", "top"]);
    let (a, b) = (
        f.run.with_file_name("daemon.png"),
        f.run.with_file_name("fresh.png"),
    );
    let r = cli(&f, &["render", "top", "--out", a.to_str().unwrap()]);
    assert_eq!(r["ok"], true, "{r}");
    let r = cli(
        &f,
        &["--no-daemon", "render", "top", "--out", b.to_str().unwrap()],
    );
    assert_eq!(r["ok"], true, "{r}");
    assert!(
        std::fs::read(&a).unwrap() == std::fs::read(&b).unwrap(),
        "the daemon drew another model than a fresh process"
    );
    assert!(
        std::fs::read(&a).unwrap() != std::fs::read(&warm).unwrap(),
        "the 30 mm bolts drew as the 10 mm ones"
    );
    cli(&f, &["daemon", "stop"]);
}

/// A project whose daemon takes `starts_ms` to start (#1875), and is given
/// up on after `limit_ms`.
struct Slow {
    f: Fixture,
    starts_ms: &'static str,
    limit_ms: &'static str,
}

impl Slow {
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(cargo_bin("ryucad"));
        c.current_dir(&self.f.root)
            .args(args)
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env(RUNTIME_DIR_VAR, &self.f.run)
            .env("RYUCAD_CONFIG_DIR", self.f.run.with_file_name("config"))
            .env("RYUCAD_CACHE_DIR", self.f.run.with_file_name("cache"))
            // A daemon that started after its test ends goes by itself.
            .env("RYUCAD_IDLE_TIMEOUT", "5")
            .env(ryu_session::daemon::TEST_START_VAR, self.starts_ms)
            .env(ryu_session::client::TEST_ALIVE_WAIT_VAR, self.limit_ms)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    fn run(&self, args: &[&str]) -> (i32, Value, String) {
        let out = self.cmd(args).output().unwrap();
        (
            out.status.code().unwrap(),
            serde_json::from_slice(&out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }
}

fn slow(starts_ms: &'static str, limit_ms: &'static str) -> Slow {
    Slow {
        f: fixture(),
        starts_ms,
        limit_ms,
    }
}

/// #1875: past the 5 s the CLI once waited, the daemon still answers, and
/// only stderr says that it was waited for.
#[test]
fn a_slow_daemon_is_waited_for_and_only_stderr_says_so() {
    let p = slow("6000", "60000");
    let (code, v, err) = p.run(&["part", "create", "a"]);
    assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{v}");
    assert_eq!(v["warnings"], serde_json::json!([]), "{v}");
    assert_eq!(
        err.trim(),
        "ryucad: waiting for the project's daemon to start"
    );
    let (_, v, err) = p.run(&["part", "list"]);
    assert_eq!((v["ok"].as_bool(), err.as_str()), (Some(true), ""), "{v}");
}

/// #2553: a write runs here too, the write lock keeping it apart from
/// what that daemon writes once it is up.
#[test]
fn a_write_runs_in_process_while_the_daemon_is_still_starting() {
    let p = slow("20000", "300");
    for args in [&["part", "create", "a"][..], &["part", "list"]] {
        let (code, v, _) = p.run(args);
        assert_eq!(code, 0, "{v}");
        let warning = v["warnings"][0].as_str().unwrap();
        assert!(warning.ends_with("; ran in process"), "{warning}");
    }
    assert!(p.f.root.join("parts/a").exists());
}

#[test]
fn a_session_goes_through_its_daemon_once_that_is_up() {
    let p = slow("3000", "300");
    let mut child = p.cmd(&["session", "--stdio"]).spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut to = child.stdin.take().unwrap();
    let mut ask = |method: &str, params: Value| -> Value {
        let req =
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        writeln!(to, "{req}").unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    // Each answered, here or there; only the daemon can undo one.
    let start = Instant::now();
    for k in 0.. {
        let v = ask("part.create", serde_json::json!({"part": format!("a{k}")}));
        assert!(v["result"].is_object(), "{v}");
        if ask("undo", serde_json::json!({}))["result"].is_object() {
            assert!(k > 0, "the daemon was up at once");
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(p.f.root.join("parts/a0").exists());
    drop(to);
    assert!(child.wait().unwrap().success());
}

/// The advice of `undo` with no daemon: to drop a flag only if it was given.
#[test]
fn undo_without_a_daemon_says_what_to_do() {
    let p = slow("20000", "300");
    let text = |args: &[&str]| {
        p.run(args).1["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(text(&["--no-daemon", "undo"]).contains("drop --no-daemon"));
    let e = text(&["undo"]);
    assert!(e.contains("try again") && !e.contains("--no-daemon"), "{e}");
    // A read that needs the live session runs here, and says the same.
    let e = text(&["select", "a"]);
    assert!(e.contains("try again") && !e.contains("--no-daemon"), "{e}");
}

/// Ctrl+C while the daemon starts: the CLI goes at once, a long request
/// too, nothing is sent, and the daemon is left to start.
#[cfg(unix)]
#[test]
fn ctrl_c_while_waiting_stops_at_once() {
    for (args, code) in [
        (&["part", "create", "a"][..], None),
        (&["check"][..], Some(4)),
    ] {
        let p = slow("8000", "60000");
        let child = p.cmd(args).spawn().unwrap();
        // Its daemon was started, so it waits.
        let log = p.f.endpoint().log;
        let start = Instant::now();
        while !log.exists() {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(500));
        let at = Instant::now();
        // SAFETY: a signal to a child this test spawned.
        assert_eq!(
            unsafe { libc::kill(i32::try_from(child.id()).unwrap(), libc::SIGINT) },
            0
        );
        let out = child.wait_with_output().unwrap();
        assert!(at.elapsed() < Duration::from_secs(3), "{:?}", at.elapsed());
        assert_eq!(out.status.code(), code, "{args:?}");
        if code.is_some() {
            let v: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(v["error"]["code"], "cancelled", "{v}");
        }
        assert!(!p.f.root.join("parts/a").exists());
        let start = Instant::now();
        while !std::fs::read_to_string(&log).unwrap().contains("serving") {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// #2553: writes waiting in one daemon for another process's lock wait side
/// by side, not one after another.
#[test]
fn writes_kept_waiting_together_are_busy_together() {
    let f = fixture();
    let _held = with_env(&f.run, || {
        ryu_session::lock::try_take::<ryucad::Cad>(&f.root, "import").unwrap()
    });
    let limit = Duration::from_secs(2);
    let ms = limit.as_millis().to_string();
    let mut d = f.start_with(600, &[(ryu_session::lock::TEST_WAIT_VAR, &ms)]);
    let start = Instant::now();
    std::thread::scope(|s| {
        for k in 0..6 {
            let f = &f;
            s.spawn(move || {
                let v = cli(f, &["part", "create", &format!("a{k}")]);
                assert_eq!(v["error"]["code"], "busy", "{v}");
            });
        }
    });
    let took = start.elapsed();
    assert!(took >= limit && took < limit * 4, "{took:?}");
    cli(&f, &["daemon", "stop"]);
    d.wait().unwrap();
}

/// #2620: a write whose client went (Ctrl+C, killed) while it waited for
/// another process's lock is never made: the project is as it was, and the
/// activity log says nothing of it.
#[test]
fn a_waiting_write_whose_client_went_is_never_made() {
    let f = fixture();
    let mut d = f.start_with(600, &[]);
    assert_eq!(cli(&f, &["part", "create", "kept"])["ok"], true);
    let state = |f: &Fixture| {
        let log = cli(f, &["activity"]);
        assert_eq!(log["ok"], true, "{log}");
        (tree(&f.root), log["result"].clone())
    };
    let before = state(&f);
    let created = |n: u64| {
        let conn = f.connect().unwrap();
        let v = ask(&conn, &Request::DaemonStatus { timings: true }).unwrap();
        v["timings"]["methods"]["part.create"]["count"] == n
    };
    assert!(created(1));
    let held = with_env(&f.run, || {
        ryu_session::lock::try_take::<ryucad::Cad>(&f.root, "import").unwrap()
    });
    let req = Request::PartCreate {
        part: "late".into(),
        kind: None,
    };
    let mut conn = f.connect().unwrap();
    conn.write_all(format!("{}\n", rpc_request(1, &req)).as_bytes())
        .unwrap();
    drop(conn);
    // It ends while the lock is still held.
    f.wait_until(|| created(2));
    drop(held);
    assert_eq!(state(&f), before);
    // The next one is made as ever.
    assert_eq!(cli(&f, &["part", "create", "late"])["ok"], true);
    cli(&f, &["daemon", "stop"]);
    d.wait().unwrap();
}

/// #2553: 25 features added through the daemon and 25 beside it by
/// processes working without one: the part lists every one.
#[test]
fn two_processes_adding_features_lose_none() {
    let f = fixture();
    assert_eq!(cli(&f, &["part", "create", "p"])["ok"], true);
    let add = |who: &str, extra: &[&str]| {
        for k in 0..25 {
            let id = format!("{who}{k}");
            let mut args = vec!["feature", "add", "p", "box", "--id", &id];
            args.extend(["--param", "x=1", "--param", "y=1", "--param", "z=1"]);
            args.extend(extra);
            let v = cli(&f, &args);
            assert_eq!(v["ok"], true, "{v}");
        }
    };
    std::thread::scope(|s| {
        s.spawn(|| add("a", &[]));
        s.spawn(|| add("b", &["--no-daemon"]));
    });
    let v = cli(&f, &["feature", "list", "p"]);
    assert_eq!(v["result"]["features"].as_array().unwrap().len(), 50, "{v}");
    cli(&f, &["daemon", "stop"]);
}

/// #2686: a command working by itself says on stderr what its write waits
/// for, once, and its answer is the same.
#[test]
fn a_write_without_a_daemon_says_what_it_waits_for() {
    let f = fixture();
    let held = with_env(&f.run, || {
        ryu_session::lock::try_take::<ryucad::Cad>(&f.root, "import").unwrap()
    });
    let create = || {
        let out = Command::new(cargo_bin("ryucad"))
            .args(["part", "create", "a", "--no-daemon"])
            .current_dir(&f.root)
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env(RUNTIME_DIR_VAR, &f.run)
            .env("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"))
            .env("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"))
            // Past the 5 s after which it says so.
            .env(ryu_session::lock::TEST_WAIT_VAR, "7000")
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        let said = String::from_utf8(out.stderr).unwrap();
        (out.status.code().unwrap(), v, said)
    };
    let (code, v, said) = create();
    assert_eq!(
        (code, &v["error"]["code"]),
        (4, &Value::from("busy")),
        "{v}"
    );
    let line = format!(
        "ryucad: waiting for process {} (`import`) to finish writing to the project",
        std::process::id()
    );
    assert_eq!(said.lines().collect::<Vec<_>>(), [line], "{v}");
    // Nothing in the way, nothing to say.
    drop(held);
    let (code, v, said) = create();
    assert_eq!((code, said.as_str()), (0, ""), "{v}");
}

/// #2553: while another process writes, a write waits and then says who is
/// writing, through the daemon and without one; a read doesn't wait.
#[test]
fn a_write_kept_waiting_is_busy_and_a_read_is_not() {
    let f = fixture();
    let _held = with_env(&f.run, || {
        ryu_session::lock::try_take::<ryucad::Cad>(&f.root, "import").unwrap()
    });
    let run = |args: &[&str]| {
        let out = Command::new(cargo_bin("ryucad"))
            .args(args)
            .current_dir(&f.root)
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env(RUNTIME_DIR_VAR, &f.run)
            .env("RYUCAD_CONFIG_DIR", f.run.with_file_name("config"))
            .env("RYUCAD_CACHE_DIR", f.run.with_file_name("cache"))
            .env("RYUCAD_IDLE_TIMEOUT", "60")
            .env(ryu_session::lock::TEST_WAIT_VAR, "300")
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        (out.status.code().unwrap(), v)
    };
    for extra in [&[][..], &["--no-daemon"]] {
        let (code, v) = run(&[&["part", "create", "a"], extra].concat());
        let e = &v["error"];
        assert_eq!((code, &e["code"]), (4, &Value::from("busy")), "{v}");
        assert_eq!(e["details"]["pid"], std::process::id());
        assert_eq!(e["details"]["method"], "import");
        assert!(!f.root.join("parts/a").exists());
        let (code, v) = run(&[&["part", "list"], extra].concat());
        assert_eq!((code, &v["warnings"]), (0, &serde_json::json!([])), "{v}");
    }
    cli(&f, &["daemon", "stop"]);
}
