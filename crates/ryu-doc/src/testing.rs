//! Test-only helpers shared by every product (the `testing` feature).

/// Writes a program (a script, `#!` line and all) at `path`, executable,
/// for a test to run.
///
/// Never by this process: Linux refuses to run a file someone holds open
/// for writing ("Text file busy"), and a child another thread starts
/// meanwhile holds every open file until its own `exec`. A test that wrote
/// its script with `std::fs::write` and ran it failed now and then for
/// that. Here a shell writes it, so no child of this process can hold it.
#[cfg(unix)]
pub fn write_program(path: &std::path::Path, text: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut sh = Command::new("/bin/sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("/bin/sh runs");
    let mut to = sh.stdin.take().expect("piped");
    to.write_all(text.as_bytes()).expect("the shell reads");
    drop(to);
    let done = sh.wait().expect("the shell ends");
    assert!(done.success(), "{} isn't written: {done}", path.display());
}

type Saves = Vec<(std::path::PathBuf, Vec<u8>)>;

/// The files after whose writing this process panics, once each, and what
/// somebody else saves just before.
static STOPS: std::sync::Mutex<Vec<(std::path::PathBuf, Saves)>> =
    std::sync::Mutex::new(Vec::new());

/// Has the next write of `path` panic once it is written: a request that
/// stops partway through a write of several files.
pub fn panic_after_writing(path: &std::path::Path) {
    panic_after_writing_and(path, Vec::new());
}

/// [`panic_after_writing`], with somebody else saving each of `saves`
/// between the write and the panic.
pub fn panic_after_writing_and(path: &std::path::Path, saves: Saves) {
    let mut stops = STOPS.lock().unwrap_or_else(|p| p.into_inner());
    stops.push((path.to_path_buf(), saves));
}

static SAVES: std::sync::Mutex<Saves> = std::sync::Mutex::new(Vec::new());

/// Has somebody else save `bytes` at `path` just before the next write or
/// removal of it by a request whose files are kept
/// ([`crate::source::keep_found_under`]), once: a hand edit that lands
/// after the request read the file. Called again for the same path, the
/// write after that meets the next.
pub fn save_before_writing(path: &std::path::Path, bytes: impl Into<Vec<u8>>) {
    let mut saves = SAVES.lock().unwrap_or_else(|p| p.into_inner());
    saves.push((path.to_path_buf(), bytes.into()));
}

/// What [`save_anew_before_writing`] deletes before a write, and what it
/// has deleted since.
static ANEW: std::sync::Mutex<(Saves, Saves)> = std::sync::Mutex::new((Vec::new(), Vec::new()));

/// [`save_before_writing`], as a tool does that saves a file by deleting
/// it and writing it again: gone just before the write, and there once
/// somebody has waited for it ([`write_anew`]).
pub fn save_anew_before_writing(path: &std::path::Path, bytes: impl Into<Vec<u8>>) {
    let mut anew = ANEW.lock().unwrap_or_else(|p| p.into_inner());
    anew.0.push((path.to_path_buf(), bytes.into()));
}

/// Writes again each of `gone` that [`save_anew_before_writing`] deleted.
pub fn write_anew(gone: &[std::path::PathBuf]) {
    let mut anew = ANEW.lock().unwrap_or_else(|p| p.into_inner());
    anew.1.retain(|(p, bytes)| {
        let here = gone.contains(p);
        if here {
            std::fs::write(p, bytes).unwrap();
        }
        !here
    });
}

pub(crate) fn save_before(path: &std::path::Path) {
    let mut anew = ANEW.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(i) = anew.0.iter().position(|(p, _)| p == path) {
        let save = anew.0.remove(i);
        std::fs::remove_file(path).unwrap();
        anew.1.push(save);
    }
    drop(anew);
    let mut saves = SAVES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(i) = saves.iter().position(|(p, _)| p == path) {
        let (p, bytes) = saves.remove(i);
        std::fs::write(p, bytes).unwrap();
    }
}

pub(crate) fn stop_after(path: &std::path::Path) {
    let mut stops = STOPS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(i) = stops.iter().position(|(p, _)| p == path) {
        let (_, saves) = stops.remove(i);
        drop(stops);
        for (p, bytes) in saves {
            std::fs::create_dir_all(p.parent().expect("a file's folder")).unwrap();
            std::fs::write(p, bytes).unwrap();
        }
        panic!("stopped after writing {}", path.display());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::write_program;
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Programs written and run while other threads start processes: none
    /// is refused as busy (a few in a hundred are, written here).
    #[test]
    fn a_program_runs_while_other_threads_start_processes() {
        let dir = tempfile::tempdir().unwrap();
        let done = AtomicBool::new(false);
        let mut refused = Vec::new();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        let _ = Command::new("/bin/sh").args(["-c", ":"]).status();
                    }
                });
            }
            for i in 0..200 {
                let p = dir.path().join(format!("p{i}"));
                write_program(&p, "#!/bin/sh\necho \"ran $1\"\n");
                match Command::new(&p).arg("x").output() {
                    Ok(o) if o.stdout == b"ran x\n" => {}
                    other => refused.push(format!("{i}: {other:?}")),
                }
            }
            done.store(true, Ordering::Relaxed);
        });
        assert!(refused.is_empty(), "{refused:?}");
    }
}
