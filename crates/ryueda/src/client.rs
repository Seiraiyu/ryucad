//! The clients' side of the daemon: `ryu-session`'s, for ryueda.

use crate::Eda;
use crate::error::Result;
use crate::proto::{Answer, Call};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

/// Sends `req` to the project's daemon, starting one if none is running,
/// as the agent participant `name` (`agent` when `None`). `Err` means it
/// was never delivered, so running it in process instead is safe.
pub fn request(root: &Path, req: &Call, name: Option<&str>) -> Result<Result<Answer>> {
    ryu_session::client::request::<Eda>(root, req, name)
}

/// [`request`] of a long request, with `ask`'s `progress` and `token`,
/// handing each progress notification's params to `note`.
pub fn request_noting(
    root: &Path,
    req: &Call,
    name: Option<&str>,
    ask: &ryu_session::job::Ask,
    note: &mut dyn FnMut(&serde_json::Value),
) -> Result<Result<Answer>> {
    ryu_session::client::request_noting::<Eda>(root, req, name, ask, note)
}

/// Subscribes to `topics` as the agent `name` and collects notifications
/// until there are `count` of them or `timeout` passes.
pub fn watch(
    root: &Path,
    name: Option<&str>,
    topics: &[String],
    count: usize,
    timeout: Duration,
) -> Result<Value> {
    ryu_session::client::watch::<Eda>(root, name, topics, count, timeout)
}

/// The daemon's status, without starting one.
pub fn status(root: &Path) -> Result<Value> {
    ryu_session::client::status::<Eda>(root)
}

/// [`status`], with the daemon's timings by method when `timings`: time
/// waiting for its lock, holding it, and publishing (#981).
pub fn status_with(root: &Path, timings: bool) -> Result<Value> {
    ryu_session::client::status_with::<Eda>(root, timings)
}

/// Cancels the running request `token` of the agent `name` (`agent` when
/// `None`) on a connection with no hello, so it never waits for the
/// session a long request holds (#1536). `cancelled: false` when no daemon
/// runs.
pub fn cancel(root: &Path, name: Option<&str>, token: &str) -> Result<Value> {
    ryu_session::client::cancel::<Eda>(root, name, token)
}

/// Stops the project's daemon, if one is running.
pub fn stop(root: &Path) -> Result<Value> {
    ryu_session::client::stop::<Eda>(root)
}

/// Stops every ryueda daemon this user has, of any version.
pub fn stop_all() -> Result<Value> {
    ryu_session::client::stop_all::<Eda>()
}

/// Names the desktop app `ryueda open` starts, instead of finding
/// `ryueda-app`: for tests and unusual installs.
pub const APP_VAR: &str = "RYUEDA_APP";

/// Starts the desktop app on folder `dir`, and on board document
/// `BOARD/DOCUMENT` if one is given: [`APP_VAR`]'s if it names a
/// file, else `ryueda-app` beside this binary or on `PATH`; detached.
/// The app sends no signal that its window came, so it is watched for
/// [`WATCH`]: one that fails by then is [`Code::AppFailed`] with what it
/// said on stderr (#1904). Its stderr is a file, not a pipe, which would
/// break its later writes once this process has gone.
///
/// [`Code::AppFailed`]: crate::error::Code::AppFailed
pub fn open(dir: &Path, document: Option<&str>) -> Result<Value> {
    use crate::error::{Code, Error};
    use std::process::{Command, Stdio};
    let app = match std::env::var_os(APP_VAR) {
        Some(p) => Some(std::path::PathBuf::from(p)).filter(|p| p.is_file()),
        None => ryu_session::client::find_program("ryueda-app"),
    };
    let missing = || {
        Error::new(
            Code::AppNotInstalled,
            "the desktop app, ryueda-app, isn't installed; install it, or use `ryueda render` to see the sheets",
        )
    };
    let app = app.ok_or_else(missing)?;
    let mut cmd = Command::new(&app);
    cmd.arg(dir);
    if let Some(d) = document {
        cmd.args(["--document", d]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .env(OPENED_BY_VAR, "cli");
    let said = ryu_session::endpoint::runtime_dir::<Eda>()
        .ok()
        .map(|d| d.join(said_name()));
    match said.as_ref().and_then(|p| std::fs::File::create(p).ok()) {
        Some(f) => cmd.stderr(f),
        None => cmd.stderr(Stdio::null()),
    };
    let child = ryu_session::client::spawn_detached(&mut cmd);
    let failed = child.map(|mut c| (c.id(), failure(&mut c)));
    let text = said.as_ref().map(|p| {
        let bytes = std::fs::read(p).unwrap_or_default();
        // The app may still write to it: Unix lets the name go, Windows
        // leaves it for the next `open` to overwrite.
        if cfg!(unix) {
            let _ = std::fs::remove_file(p);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let (pid, failed) =
        failed.map_err(|e| missing().with("path", &app).with("why", e.to_string()))?;
    if let Some(status) = failed {
        let why = reason(&text.unwrap_or_default()).unwrap_or_else(|| match status.code() {
            Some(n) => format!("ryueda-app exited at once (code {n})"),
            None => format!("ryueda-app exited at once ({status})"),
        });
        let mut e = Error::new(Code::AppFailed, why).with("path", &app);
        if let Some(n) = status.code() {
            e = e.with("exit_code", n);
        }
        return Err(e);
    }
    let mut v = serde_json::json!({"opened": "new", "app": app, "pid": pid, "dir": dir});
    if let Some(d) = document {
        v["document"] = d.into();
    }
    Ok(v)
}

/// Set by [`open`] for the app it starts: while `open` still watches, the
/// app says why it can't run on stderr alone, with no dialog to wait on.
pub const OPENED_BY_VAR: &str = "RYUEDA_OPENED_BY";

/// How long [`open`] watches the app it started.
const WATCH: Duration = Duration::from_secs(2);

/// The app's stderr in the run folder while [`open`] watches: one a
/// process on Unix, where it is removed; one for all on Windows, where
/// the app still holds it.
fn said_name() -> String {
    if cfg!(unix) {
        format!("open-{}.err", std::process::id())
    } else {
        "open.err".to_owned()
    }
}

/// How `child` failed within [`WATCH`]; `None` when it still runs or
/// ended well (macOS's `open` and other starters do).
fn failure(child: &mut std::process::Child) -> Option<std::process::ExitStatus> {
    let end = std::time::Instant::now() + WATCH;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return (!s.success()).then_some(s),
            Err(_) => return None,
            Ok(None) if std::time::Instant::now() >= end => return None,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Why the app says it can't run: its last `ryueda-app: ` line without
/// that prefix, else the last line it wrote.
fn reason(said: &str) -> Option<String> {
    let lines = || said.lines().rev().map(str::trim).filter(|l| !l.is_empty());
    lines()
        .find_map(|l| l.strip_prefix("ryueda-app: "))
        .or_else(|| lines().next())
        .map(str::to_owned)
}

/// Each method's params that name files the daemon reads (ryueda 15.B):
/// what the CLI makes absolute against its folder (`cli::request`), for
/// JSON sent by a batch file or a stdio session.
pub const PATH_PARAMS: [(&str, &[&str]); 8] = [
    ("import.kicad", &["paths", "footprints", "models", "spice"]),
    ("import.altium", &["paths", "continuation"]),
    ("import.design", &["path", "pcb"]),
    ("board.create", &["envelope"]),
    ("board.envelope.apply", &["file"]),
    ("board.mcad", &["check"]),
    ("release.package.verify", &["file"]),
    ("bom.where_used", &["within"]),
];

/// `params` of `method` with every relative path [`PATH_PARAMS`] names
/// made absolute against `here` (a string or a list of them); a batch's
/// ops each by its own method (ryucad's `client::absolute_params`).
/// Anything else, a value that isn't a string included, is left for the
/// request's own checks.
pub fn absolute_params(method: &str, params: &mut Value, here: &Path) {
    let Some(map) = params.as_object_mut() else {
        return;
    };
    if method == "batch" {
        if let Some(Value::Array(ops)) = map.get_mut("ops") {
            for op in ops {
                let m = op
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if let Some(p) = op.get_mut("params") {
                    absolute_params(&m, p, here);
                }
            }
        }
        return;
    }
    let keys = PATH_PARAMS
        .iter()
        .find(|(m, _)| *m == method)
        .map_or(&[][..], |(_, k)| *k);
    let fix = |s: &mut Value| {
        if let Some(t) = s.as_str()
            && !t.is_empty()
            && Path::new(t).is_relative()
        {
            // As the CLI's `absolute`: canonical where it exists, plain.
            let joined = here.join(t);
            let p = joined.canonicalize().unwrap_or(joined);
            *s = Value::String(crate::source::plain(p).to_string_lossy().into_owned());
        }
    };
    for key in keys {
        match map.get_mut(*key) {
            Some(Value::Array(list)) => list.iter_mut().for_each(fix),
            Some(other) => fix(other),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn relative_paths_are_made_absolute_per_method_and_per_op() {
        let here = std::env::temp_dir().join("proj");
        let abs = |p: &str| json!(here.join(p).to_string_lossy());
        let elsewhere = std::env::temp_dir().join("b.xml");
        let mut p = json!({"name": "a", "path": "kicad/a.kicad_pro", "pcb": elsewhere});
        absolute_params("import.design", &mut p, &here);
        assert_eq!(p["path"], abs("kicad/a.kicad_pro"));
        assert_eq!(p["pcb"], json!(elsewhere));
        let mut b = json!({"ops": [
            {"method": "board.envelope.apply", "params": {"board": "m", "file": "env.json"}},
            {"method": "net.add", "params": {"block": "b", "name": "env.json"}}
        ]});
        absolute_params("batch", &mut b, &here);
        assert_eq!(b["ops"][0]["params"]["file"], abs("env.json"));
        // Only the methods' path params move: a net named like a file doesn't.
        assert_eq!(b["ops"][1]["params"]["name"], "env.json");
        let mut k = json!({"paths": ["a.kicad_sym", elsewhere]});
        absolute_params("import.kicad", &mut k, &here);
        assert_eq!(k["paths"][0], abs("a.kicad_sym"));
        assert_eq!(k["paths"][1], json!(elsewhere));
    }
}
