//! Footprint models meshed for the 3D board (ryueda 19.F, design 1361).
//! ryueda never depends on the kernel, so it runs `ryucad` as a process:
//! `ryucad mesh --step FILE --out F` for a STEP model, and `ryucad -C
//! PROJECT mesh PART --rev REV --out F` with `ryucad -C PROJECT
//! appearance PART --rev REV` for a ryucad one. The meshes come back as
//! `ryucad.mesh.1` bytes ([`ryu_mcad::mesh`]); their colours as `looks`,
//! `appearance.get`'s `solids`.
//!
//! `ryucad` is found as `ryueda open` finds the app: `RYUCAD_EXE` if it
//! names a file, else beside this executable, else on `PATH`.

use crate::error::{Code, Error, Result};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Names the ryucad to run, before any other.
pub const EXE_VAR: &str = "RYUCAD_EXE";

/// How long one model may take before its mesher is killed.
pub const CAP: Duration = Duration::from_secs(60);

/// The first ryucad release that meshes a STEP model (`mesh --step`): what
/// an older one is told to update to (#2153).
pub const RYUCAD_NEEDED: &str = "0.13.3";

/// The ryucad to mesh with: `RYUCAD_EXE` when it names a file (and
/// none when it names nothing there, so a test can turn meshing off),
/// else beside this executable, else on `PATH`.
pub fn find() -> Option<PathBuf> {
    match std::env::var_os(EXE_VAR) {
        Some(p) if !p.is_empty() => {
            let p = PathBuf::from(p);
            p.is_file().then_some(p)
        }
        _ => ryu_session::client::find_program("ryucad"),
    }
}

/// What a model is meshed from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A STEP file, named by its BLAKE3.
    Step { path: PathBuf, blake3: String },
    /// A part of a ryucad project at a revision (`None`: as it stands).
    Ryucad {
        project: PathBuf,
        part: String,
        rev: Option<String>,
    },
}

impl Source {
    /// How the model is named in a refusal: its BLAKE3, or
    /// `<project>/<part>@<rev>`.
    pub fn label(&self) -> String {
        match self {
            Source::Step { blake3, .. } => blake3.clone(),
            Source::Ryucad { project, part, rev } => format!(
                "{}/{part}@{}",
                project.display(),
                rev.as_deref().unwrap_or("")
            ),
        }
    }

    /// The runs that mesh it into `out`: the mesh, then for a ryucad
    /// part its colours (a STEP mesh answers its own).
    fn runs(&self, out: &Path) -> Vec<Vec<String>> {
        let out = out.to_string_lossy().into_owned();
        match self {
            Source::Step { path, .. } => vec![vec![
                "mesh".into(),
                "--step".into(),
                path.to_string_lossy().into_owned(),
                "--out".into(),
                out,
            ]],
            Source::Ryucad { project, part, rev } => {
                let at = |mut v: Vec<String>| {
                    let mut a = vec!["-C".to_owned(), project.to_string_lossy().into_owned()];
                    a.append(&mut v);
                    if let Some(r) = rev {
                        a.extend(["--rev".to_owned(), r.clone()]);
                    }
                    a
                };
                vec![
                    at(vec!["mesh".into(), part.clone(), "--out".into(), out]),
                    at(vec!["appearance".into(), part.clone()]),
                ]
            }
        }
    }
}

/// A model meshed: `ryucad.mesh.1` bytes and the colours of its bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct Meshed {
    pub bytes: Vec<u8>,
    pub looks: Value,
}

/// `source` meshed by `exe`, each run held to `cap`. The mesh is written
/// to a file in `scratch` (a folder of the caller's) and read back.
pub fn mesh(exe: &Path, source: &Source, scratch: &Path, cap: Duration) -> Result<Meshed> {
    let out = scratch.join(scratch_name());
    let runs = source.runs(&out);
    let mut looks = Value::Null;
    let mut answers = Vec::new();
    for args in &runs {
        answers.push(run(exe, args, source, cap).map_err(|e| {
            // ryucad refuses the command line itself: it is from before the
            // command ryueda runs.
            if e.details["error"]["code"] == "usage" {
                too_old(version(exe).as_deref())
            } else {
                e
            }
        })?);
    }
    let bytes = std::fs::read(&out)
        .map_err(|e| failed(source, None, "output").with("cause", format!("its mesh file: {e}")));
    let _ = std::fs::remove_file(&out);
    let bytes = bytes?;
    if let Some(a) = answers.first()
        && let Some(l) = a.get("looks")
    {
        looks = l.clone();
    }
    if let Some(a) = answers.get(1) {
        looks = a["solids"].clone();
    }
    ryu_mcad::mesh::decode(&bytes).map_err(|e| {
        failed(source, None, "output")
            .with("cause", format!("its mesh of {} bytes: {e:?}", bytes.len()))
    })?;
    Ok(Meshed { bytes, looks })
}

/// A scratch file's name, no two alike: the process, a count of its own,
/// and the time, for a process of the same number before it. The count and
/// the time were one number, one XORed with the other, so two meshers
/// started within a few nanoseconds could take one file (#2589).
fn scratch_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "mesh-{}-{nanos}-{}.bin",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// `mesher_failed` for `source`: ryucad's own `error`, else `reason`.
fn failed(source: &Source, error: Option<Value>, reason: &str) -> Error {
    let e = Error::new(
        Code::MesherFailed,
        format!("ryucad couldn't mesh the model {}", source.label()),
    )
    .with("model", source.label());
    match error {
        Some(v) => e.with("error", v),
        None => e.with("reason", reason),
    }
}

/// The release `exe` says it is.
fn version(exe: &Path) -> Option<String> {
    let v = call(exe, &[std::ffi::OsStr::new("--version")]).ok()?;
    v["ryucad"].as_str().map(str::to_owned)
}

/// `mesher_failed` because the ryucad found, `version`, is too old: no
/// model's fault, so it names none.
fn too_old(version: Option<&str>) -> Error {
    let found = version.map_or_else(String::new, |v| format!(" ({v})"));
    let e = Error::new(
        Code::MesherFailed,
        format!(
            "The ryucad found{found} is too old to show the parts' models: \
             update ryucad to {RYUCAD_NEEDED} or later"
        ),
    )
    .with("reason", TOO_OLD)
    .with("needed", RYUCAD_NEEDED);
    match version {
        Some(v) => e.with("version", v),
        None => e,
    }
}

/// The `reason` of a ryucad too old to mesh with.
const TOO_OLD: &str = "too_old";

/// Whether `e` says the ryucad found is too old.
pub fn is_too_old(e: &Error) -> bool {
    e.code == Code::MesherFailed && e.details["reason"] == TOO_OLD
}

/// Whether what `e` says may pass, so the model is worth another try: the
/// mesher couldn't start, was killed, took too long or answered nothing
/// readable, or a file or the disk failed, ryucad's or ryueda's own.
/// ryucad reading the model and refusing it won't pass (#2589).
pub fn may_pass(e: &Error) -> bool {
    if e.code != Code::MesherFailed {
        return e.code == Code::Io;
    }
    match &e.details["error"] {
        Value::Null => e.details["reason"] != TOO_OLD,
        own => own["code"] == "io",
    }
}

/// Runs `exe args`, killed past `cap`; its answer's `result`, or
/// `mesher_failed` with its `error`.
fn run(exe: &Path, args: &[String], source: &Source, cap: Duration) -> Result<Value> {
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // A ryucad part is meshed in process: no daemon left behind.
        .env("RYUCAD_NO_DAEMON", "1")
        .spawn()
        .map_err(|e| failed(source, None, "spawn").with("cause", e.to_string()))?;
    let mut stdout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut s);
        s
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < cap => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed(source, None, "timeout"));
            }
        }
    };
    let text = reader.join().unwrap_or_default();
    // What it said, cut short, and how it ended.
    let unread = |why: String| {
        let said: String = text.trim().chars().take(200).collect();
        failed(source, None, "output").with("cause", format!("{why}; {status}; it said {said:?}"))
    };
    let v: Value = serde_json::from_str(text.trim()).map_err(|e| unread(e.to_string()))?;
    if v["ok"] == true {
        Ok(v["result"].clone())
    } else if v["error"].is_object() {
        Err(failed(source, Some(v["error"].clone()), ""))
    } else {
        Err(unread("neither a result nor an error".to_owned()))
    }
}

/// `mesher_not_installed` for the model `label`.
pub fn not_installed(label: &str) -> Error {
    Error::new(
        Code::MesherNotInstalled,
        "Install ryucad to see the parts' models: none at RYUCAD_EXE, beside ryueda or on PATH",
    )
    .with("model", label)
}

/// What a ryucad model's mesh is kept under: BLAKE3 over `ryucad`, the
/// project's commit for the revision asked (or the working tree's
/// state, which the caller names), and the part.
pub fn ryucad_key(commit: &str, part: &str) -> String {
    let mut h = blake3::Hasher::new();
    for s in ["ryucad", commit, part] {
        h.update(s.as_bytes());
        h.update(&[0]);
    }
    h.finalize().to_hex().to_string()
}

/// Where the window's Open in ryucad keeps board `board`'s ryucad
/// project: under the parts cache (`<cache>/ryucad/<board>`), else the
/// temporary folder. Never in the ryueda project.
pub fn ryucad_dir(board: &str) -> PathBuf {
    crate::parts::cache_root()
        .unwrap_or_else(|_| std::env::temp_dir().join("ryueda-cache"))
        .join("ryucad")
        .join(board)
}

/// Runs `exe` with `args` to its end and reads its one JSON answer:
/// `result`, or its `error`. ryucad's runs are in process
/// (`RYUCAD_NO_DAEMON`), so no daemon is left behind.
fn call(exe: &Path, args: &[&std::ffi::OsStr]) -> Result<Value> {
    let out = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .env("RYUCAD_NO_DAEMON", "1")
        .output()
        .map_err(|e| Error::new(Code::Io, format!("{} can't be run: {e}", exe.display())))?;
    let v: Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| Error::new(Code::Daemon, format!("{} answered no JSON", exe.display())))?;
    if v["ok"] == true {
        return Ok(v["result"].clone());
    }
    Err(serde_json::from_value(v["error"].clone())
        .unwrap_or_else(|_| Error::new(Code::Daemon, format!("{} failed: {v}", exe.display()))))
}

/// Opens board `board` of the ryueda project `project` in ryucad
/// (ryueda 19.F): its PCBA written by `ryueda board mcad` into
/// `<dir>/pcba`, a ryucad project at `dir` made (`ryucad init`) and the
/// PCBA imported the first time, imported again over itself (`--update`)
/// after, then `ryucad open` started on it, not waited for. Answers the
/// project's folder.
pub fn open_in_ryucad(
    ryueda: &Path,
    ryucad: &Path,
    project: &Path,
    board: &str,
    dir: &Path,
) -> Result<PathBuf> {
    let os = |s: &'static str| std::ffi::OsStr::new(s);
    let pcba = dir.join("pcba");
    let written = call(
        ryueda,
        &[
            os("-C"),
            project.as_os_str(),
            os("board"),
            os("mcad"),
            std::ffi::OsStr::new(board),
            os("--out"),
            pcba.as_os_str(),
        ],
    )?;
    let name = written["file_name"]
        .as_str()
        .ok_or_else(|| Error::new(Code::Daemon, "board mcad named no file"))?
        .to_owned();
    let file = pcba.join(&name);
    if dir.join("ryucad.json").is_file() {
        let imported = format!("imports/{name}");
        call(
            ryucad,
            &[
                os("-C"),
                dir.as_os_str(),
                os("import"),
                os("--update"),
                std::ffi::OsStr::new(&imported),
                file.as_os_str(),
            ],
        )?;
    } else {
        call(ryucad, &[os("-C"), dir.as_os_str(), os("init")])?;
        call(
            ryucad,
            &[os("-C"), dir.as_os_str(), os("import"), file.as_os_str()],
        )?;
    }
    let mut open = Command::new(ryucad);
    open.arg("open")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    spawn_reaped(&mut open)
        .map_err(|e| Error::new(Code::Io, format!("ryucad open can't be run: {e}")))?;
    Ok(dir.to_path_buf())
}

/// `cmd` started and not waited for here: a thread of its own waits for
/// it, so it never stays a zombie of the caller's (the window clicks Open
/// in ryucad as often as it likes). Its pid, and the thread, which ends
/// when the child does.
fn spawn_reaped(cmd: &mut Command) -> std::io::Result<(u32, std::thread::JoinHandle<()>)> {
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let reaper = std::thread::Builder::new()
        .name("ryucad open".into())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok((pid, reaper))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step() -> Source {
        Source::Step {
            path: "/m/a.step".into(),
            blake3: "ab".repeat(32),
        }
    }

    #[test]
    fn a_step_model_is_one_run_and_a_ryucad_part_two() {
        let out = Path::new("/t/o.bin");
        assert_eq!(
            step().runs(out),
            [["mesh", "--step", "/m/a.step", "--out", "/t/o.bin"]]
        );
        let r = Source::Ryucad {
            project: "/p".into(),
            part: "bracket".into(),
            rev: Some("v1".into()),
        };
        assert_eq!(
            r.runs(out),
            [
                vec![
                    "-C", "/p", "mesh", "bracket", "--out", "/t/o.bin", "--rev", "v1"
                ],
                vec!["-C", "/p", "appearance", "bracket", "--rev", "v1"],
            ]
        );
        assert_eq!(r.label(), "/p/bracket@v1");
    }

    #[test]
    fn a_ryucad_models_key_moves_with_its_commit_and_part() {
        let k = ryucad_key("c1", "p");
        assert_eq!(k.len(), 64);
        assert_ne!(k, ryucad_key("c2", "p"));
        assert_ne!(k, ryucad_key("c1", "q"));
        assert_ne!(ryucad_key("c1p", ""), ryucad_key("c1", "p"));
    }

    /// #2589: two meshers never share a scratch file, however close they
    /// start.
    #[test]
    fn no_two_scratch_files_are_named_alike() {
        let each = 5_000;
        let all: std::collections::BTreeSet<String> = std::thread::scope(|s| {
            let t: Vec<_> = (0..4)
                .map(|_| s.spawn(|| (0..each).map(|_| scratch_name()).collect::<Vec<_>>()))
                .collect();
            t.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(all.len(), 4 * each);
    }

    #[test]
    fn a_missing_exe_is_not_installed_and_cant_be_run() {
        let e = not_installed("x");
        assert_eq!(e.code, Code::MesherNotInstalled);
        let dir = std::env::temp_dir();
        let e = mesh(Path::new("/no/such/ryucad"), &step(), &dir, CAP).unwrap_err();
        assert_eq!(
            (e.code, &e.details["reason"]),
            (Code::MesherFailed, &json!("spawn"))
        );
    }

    /// A fake ryucad: a shell script in a folder of its own.
    #[cfg(unix)]
    fn fake(dir: &Path, body: &str) -> PathBuf {
        let p = dir.join("ryucad");
        ryu_doc::testing::write_program(&p, &format!("#!/bin/sh\n{body}\n"));
        p
    }

    #[cfg(unix)]
    #[test]
    fn ryucads_own_error_and_a_hang_are_refusals() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake(
            dir.path(),
            r#"echo '{"ok":false,"error":{"code":"step_unreadable","message":"no"}}'; exit 1"#,
        );
        let e = mesh(&exe, &step(), dir.path(), CAP).unwrap_err();
        assert_eq!(e.code, Code::MesherFailed);
        assert_eq!(e.details["error"]["code"], "step_unreadable");
        assert_eq!(e.details["model"], "ab".repeat(32));
        assert!(!may_pass(&e));
        assert!(!may_pass(&too_old(None)));
        let exe = fake(dir.path(), "sleep 30");
        let t = Instant::now();
        let e = mesh(&exe, &step(), dir.path(), Duration::from_millis(300)).unwrap_err();
        assert_eq!(e.details["reason"], "timeout");
        assert!(may_pass(&e));
        assert!(t.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn a_mesh_written_is_read_back_with_its_looks() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = ryu_mcad::mesh::encode(&[], false);
        let mesh_file = dir.path().join("fixture.mesh");
        std::fs::write(&mesh_file, &bytes).unwrap();
        // Copies the fixture to the path after --out.
        let exe = fake(
            dir.path(),
            &format!(
                r##"while [ "$1" != "--out" ]; do shift; done; cp {} "$2"; echo '{{"ok":true,"result":{{"looks":[{{"colour":"#ff0000"}}]}}}}'"##,
                mesh_file.display()
            ),
        );
        let m = mesh(&exe, &step(), dir.path(), CAP).unwrap();
        assert_eq!(m.bytes, bytes);
        assert_eq!(m.looks, json!([{"colour": "#ff0000"}]));
        // The scratch file is gone.
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            2,
            "only the fake and its fixture remain"
        );
    }

    #[cfg(unix)]
    #[test]
    fn open_in_ryucad_makes_the_project_once_and_imports_again_after() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("argv.log");
        let script = |name: &str, answer: &str| {
            let p = dir.path().join(name);
            ryu_doc::testing::write_program(
                &p,
                &format!(
                    "#!/bin/sh\necho \"{name} $*\" >> {}\necho '{{\"ok\":true,\"result\":{answer}}}'\n",
                    log.display()
                ),
            );
            p
        };
        let ryueda = script("ryueda", r#"{"file_name":"main.pcba.json"}"#);
        let ryucad = script("ryucad", "{}");
        let project = Path::new("/proj");
        let out = dir.path().join("rc");
        let lines = |n: usize| -> Vec<String> {
            // `open` isn't waited for: wait for its line.
            for _ in 0..500 {
                let t = std::fs::read_to_string(&log).unwrap_or_default();
                if t.lines().count() >= n {
                    return t.lines().map(str::to_owned).collect();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("{n} lines never came: {:?}", std::fs::read_to_string(&log));
        };
        let d = out.display();
        assert_eq!(
            open_in_ryucad(&ryueda, &ryucad, project, "main", &out).unwrap(),
            out
        );
        assert_eq!(
            lines(4),
            [
                format!("ryueda -C /proj board mcad main --out {d}/pcba"),
                format!("ryucad -C {d} init"),
                format!("ryucad -C {d} import {d}/pcba/main.pcba.json"),
                format!("ryucad open {d}"),
            ]
        );
        // Made: imported again over itself.
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("ryucad.json"), "{}").unwrap();
        std::fs::remove_file(&log).unwrap();
        open_in_ryucad(&ryueda, &ryucad, project, "main", &out).unwrap();
        assert_eq!(
            lines(3)[1],
            format!("ryucad -C {d} import --update imports/main.pcba.json {d}/pcba/main.pcba.json")
        );
        // A refusal is ryueda's own error.
        let bad = dir.path().join("bad");
        ryu_doc::testing::write_program(
            &bad,
            "#!/bin/sh\necho '{\"ok\":false,\"error\":{\"code\":\"not_found\",\"message\":\"no board x\"}}'\nexit 1\n",
        );
        let e = open_in_ryucad(&bad, &ryucad, project, "x", &out).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
    }

    /// Open in ryucad's child is reaped once it ends: no `<defunct>` is
    /// left behind a click (the e2e of ryueda 19.F, F1).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_started_child_is_reaped_when_it_ends() {
        let (pid, reaper) = spawn_reaped(&mut Command::new("true")).unwrap();
        reaper.join().unwrap();
        // Waited for: its pid is gone, not a zombie.
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "{:?}",
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
        );
    }
}
