//! File events on Windows through ReadDirectoryChangesW directly (#2264).
//!
//! notify 8's watcher cancels a folder's read and closes the folder's
//! handle before the read's callback has run. A change that finished just
//! before the cancel then runs a callback that reads again on the closed
//! handle's number, which another thread may have been given meanwhile.
//! This watcher has no callbacks: its thread waits on an event for each
//! folder, and a folder's handle is closed only once its last read has
//! ended, by the thread that made it.
//!
//! notify also dropped the read that says too much changed to list; here
//! it asks for a full check.

use super::{Origin, Raw};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::JoinHandle;
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    ERROR_IO_INCOMPLETE, ERROR_NOTIFY_ENUM_DIR, HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SECURITY,
    FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    ReadDirectoryChangesW,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects,
};

/// What notify asked for.
const CHANGES: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_DIR_NAME
    | FILE_NOTIFY_CHANGE_ATTRIBUTES
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE
    | FILE_NOTIFY_CHANGE_CREATION
    | FILE_NOTIFY_CHANGE_SECURITY;

/// A read's buffer in 32-bit words, which its records are aligned to:
/// 64 KB, the most a folder on a network drive takes.
const WORDS: usize = 16 * 1024;

/// How long a drop waits for the thread, which answers in milliseconds.
/// One stuck in Windows, or in its handler, is left behind, so closing a
/// session always ends.
const STOP_WAIT: Duration = Duration::from_secs(5);

/// The event thread, stopped and waited for when dropped.
pub(super) struct Watcher {
    stop: Arc<OwnedHandle>,
    /// Hears nothing; hung up when the thread has closed its folders.
    ended: Receiver<()>,
    thread: Option<JoinHandle<()>>,
    wait: Duration,
}

impl Watcher {
    /// Watches each `(folder, recursive)`, calling `on` for each event. An
    /// error says why a folder can't be watched.
    pub(super) fn start(
        folders: &[(&Path, bool)],
        on: impl FnMut(Raw, Origin) + Send + 'static,
    ) -> Result<Watcher, String> {
        let stop = Arc::new(event().map_err(|e| e.to_string())?);
        let mut opened = Vec::new();
        for (path, all) in folders {
            opened.push(Folder::open(path, *all).map_err(|e| format!("{}: {e}", path.display()))?);
        }
        let (armed, ready) = channel::<Result<(), String>>();
        let (held, ended) = channel::<()>();
        let stopping = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("ryu-watch".into())
            .spawn(move || {
                // Hung up after everything else here is gone.
                let _held = held;
                let (mut folders, mut on) = (opened, on);
                // Read from this thread: Windows ends a thread's reads
                // with the thread.
                for f in &mut folders {
                    if let Err(e) = f.read() {
                        let _ = armed.send(Err(format!("{}: {e}", f.path.display())));
                        return;
                    }
                }
                let _ = armed.send(Ok(()));
                run(&mut folders, &stopping, &mut on);
            })
            .map_err(|e| e.to_string())?;
        // Changes are kept from the first read on, so it is waited for.
        match ready.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err("the event thread ended".to_owned()),
        }
        Ok(Watcher {
            stop,
            ended,
            thread: Some(thread),
            wait: STOP_WAIT,
        })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: an event this watcher holds.
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        if self.ended.recv_timeout(self.wait) == Err(RecvTimeoutError::Timeout) {
            return;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A manual-reset event, not set: a read clears its own when it starts.
fn event() -> std::io::Result<OwnedHandle> {
    // SAFETY: no attributes, no name; the handle is owned from here.
    unsafe {
        let h = CreateEventW(null(), 1, 0, null());
        if h.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(h))
    }
}

/// What a read writes to until it ends.
struct Read {
    over: OVERLAPPED,
    buffer: [u32; WORDS],
}

/// A watched folder and the read waiting for its next changes.
struct Folder {
    path: PathBuf,
    all: bool,
    dir: OwnedHandle,
    /// Set when the read ends.
    done: OwnedHandle,
    /// From a box, freed by the drop. Windows writes to it while `reading`.
    read: *mut Read,
    reading: bool,
}

// SAFETY: `read` is this folder's alone, and handles may cross threads.
unsafe impl Send for Folder {}

impl Folder {
    fn open(path: &Path, all: bool) -> std::io::Result<Folder> {
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `name` ends in 0; the handle is owned from here.
        let dir = unsafe {
            let h = CreateFileW(
                name.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_DELETE | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                return Err(std::io::Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(h)
        };
        let done = event()?;
        Ok(Folder {
            path: path.to_path_buf(),
            all,
            dir,
            done,
            read: Box::into_raw(Box::new(Read {
                over: OVERLAPPED::default(),
                buffer: [0; WORDS],
            })),
            reading: false,
        })
    }

    /// Asks for the next changes. Windows keeps those made between a read
    /// and the next on the handle.
    fn read(&mut self) -> std::io::Result<()> {
        // SAFETY: no read is waiting, so `read` is this thread's; it lives
        // until the read has ended (`Drop`).
        let ok = unsafe {
            (*self.read).over = OVERLAPPED {
                hEvent: self.done.as_raw_handle(),
                ..OVERLAPPED::default()
            };
            ReadDirectoryChangesW(
                self.dir.as_raw_handle(),
                (&raw mut (*self.read).buffer).cast(),
                (WORDS * 4) as u32,
                self.all.into(),
                CHANGES,
                null_mut(),
                &raw mut (*self.read).over,
                None,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        self.reading = true;
        Ok(())
    }

    /// The names the read brought, or `None` while it waits. An empty list
    /// is too many changes to name.
    fn changed(&mut self) -> Option<std::io::Result<Vec<PathBuf>>> {
        let mut bytes = 0u32;
        // SAFETY: `over` is the waiting read's.
        let ok = unsafe {
            GetOverlappedResult(
                self.dir.as_raw_handle(),
                &raw const (*self.read).over,
                &mut bytes,
                0,
            )
        };
        if ok == 0 {
            let e = std::io::Error::last_os_error();
            return match e.raw_os_error().map(|c| c as u32) {
                Some(ERROR_IO_INCOMPLETE) => None,
                Some(ERROR_NOTIFY_ENUM_DIR) => {
                    self.reading = false;
                    Some(Ok(Vec::new()))
                }
                _ => {
                    self.reading = false;
                    Some(Err(e))
                }
            };
        }
        self.reading = false;
        // SAFETY: the read has ended, so the buffer is this thread's.
        let buffer = unsafe { &(*self.read).buffer };
        let words = (bytes as usize).div_ceil(4).min(WORDS);
        Some(Ok(names(&buffer[..words])
            .iter()
            .map(|n| self.path.join(std::ffi::OsString::from_wide(n)))
            .collect()))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // SAFETY: the read is cancelled and waited for while its folder is
        // still open, so `read` is free of it; the handles close after.
        unsafe {
            if self.reading {
                let (dir, over) = (self.dir.as_raw_handle(), &raw const (*self.read).over);
                CancelIoEx(dir, over);
                GetOverlappedResult(dir, over, &mut 0, 1);
            }
            drop(Box::from_raw(self.read));
        }
    }
}

/// The names in a read's records (FILE_NOTIFY_INFORMATION): the offset of
/// the next, what happened, the name's length in bytes, the name.
fn names(words: &[u32]) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&[next, _action, bytes]) = words.get(at..at + 3) {
        let units = bytes as usize / 2;
        let Some(name) = words.get(at + 3..at + 3 + units.div_ceil(2)) else {
            break;
        };
        out.push(
            name.iter()
                .flat_map(|w| [*w as u16, (*w >> 16) as u16])
                .take(units)
                .collect(),
        );
        if next < 4 {
            break;
        }
        at += next as usize / 4;
    }
    out
}

/// Hands on what the folders' reads bring until told to stop. A folder
/// that can't be read again ends it: no marker is heard after that, so
/// every request checks every file rather than miss a change.
fn run(folders: &mut [Folder], stop: &OwnedHandle, on: &mut dyn FnMut(Raw, Origin)) {
    let waits: Vec<HANDLE> = std::iter::once(stop.as_raw_handle())
        .chain(folders.iter().map(|f| f.done.as_raw_handle()))
        .collect();
    loop {
        // SAFETY: handles this thread's caller holds.
        let woke =
            unsafe { WaitForMultipleObjects(waits.len() as u32, waits.as_ptr(), 0, INFINITE) };
        // The first is the stop, and the lowest one set is named.
        if woke == 0 {
            return;
        }
        if woke == WAIT_FAILED {
            on(Raw::Failed, Origin::default());
            return;
        }
        // Each is asked, so a busy project can't hold its markers back.
        for f in &mut *folders {
            let Some(got) = f.changed() else { continue };
            let again = f.read();
            match &got {
                Ok(names) if names.is_empty() => on(Raw::Overflow, Origin::default()),
                Ok(names) => names
                    .iter()
                    .for_each(|p| on(Raw::Path(p), Origin::default())),
                Err(_) => {}
            }
            if got.is_err() || again.is_err() {
                // The folder itself deleted, or a drive gone.
                on(Raw::Failed, Origin::default());
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::TryRecvError;
    use std::time::Instant;

    const SOON: Duration = Duration::from_secs(10);

    fn root() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        (d, root)
    }

    /// Everything a watcher says of `root`, as text.
    fn heard(root: &Path) -> (Watcher, Receiver<String>) {
        let (tx, rx) = channel();
        let w = Watcher::start(&[(root, true)], move |raw, _| {
            let _ = tx.send(match raw {
                Raw::Path(p) => p.display().to_string(),
                Raw::Overflow => "overflow".to_owned(),
                Raw::Failed => "failed".to_owned(),
            });
        })
        .unwrap();
        (w, rx)
    }

    fn until(rx: &Receiver<String>, want: &str) {
        let end = Instant::now() + SOON;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let got = rx.recv_timeout(left);
            if got.as_deref() == Ok(want) {
                return;
            }
            assert!(got.is_ok(), "never heard {want}: {got:?}");
        }
    }

    /// Files made, renamed and removed, one with a name outside ASCII and
    /// one in a folder made after the watch, are each named.
    #[test]
    fn names_what_changed() {
        let (_d, root) = root();
        let (_w, rx) = heard(&root);
        std::fs::create_dir(root.join("made")).unwrap();
        for name in ["a", "né 図.json", r"made\deep.json"] {
            let at = root.join(name);
            std::fs::write(&at, b"x").unwrap();
            until(&rx, &at.display().to_string());
        }
        std::fs::rename(root.join("a"), root.join("b")).unwrap();
        until(&rx, &root.join("b").display().to_string());
        std::fs::remove_file(root.join("b")).unwrap();
        until(&rx, &root.join("b").display().to_string());
    }

    /// Dropped while events pour in and its folder deleted at once, the
    /// watcher has let go of its handler by the time the drop returns
    /// (#2264).
    #[test]
    fn a_dropped_watcher_has_stopped() {
        for _ in 0..50 {
            let (d, root) = root();
            let (w, rx) = heard(&root);
            let at = root.clone();
            let writer = std::thread::spawn(move || {
                for k in 0..100 {
                    let _ = std::fs::write(at.join(format!("f{}", k % 20)), k.to_string());
                }
            });
            rx.recv_timeout(SOON).expect("an event");
            drop(w);
            loop {
                match rx.try_recv() {
                    Ok(_) => continue,
                    Err(e) => {
                        assert_eq!(e, TryRecvError::Disconnected);
                        break;
                    }
                }
            }
            writer.join().unwrap();
            drop(d);
        }
    }

    /// A handler that never comes back doesn't hold a drop past its wait.
    #[test]
    fn a_stuck_handler_is_left_behind() {
        let (_d, root) = root();
        let (inside, entered) = channel::<()>();
        let (release, held) = channel::<()>();
        let mut w = Watcher::start(&[(&root, true)], move |_, _| {
            let _ = inside.send(());
            let _ = held.recv();
        })
        .unwrap();
        w.wait = Duration::from_millis(300);
        std::fs::write(root.join("f"), b"x").unwrap();
        entered.recv_timeout(SOON).expect("an event");
        let (done, dropped) = channel::<Duration>();
        std::thread::spawn(move || {
            let t = Instant::now();
            drop(w);
            let _ = done.send(t.elapsed());
        });
        let took = dropped.recv_timeout(SOON).expect("the drop ends");
        assert!(
            took >= Duration::from_millis(300),
            "it didn't wait: {took:?}"
        );
        drop(release);
    }

    /// More changes than a read holds, made while the handler is busy, ask
    /// for a full check.
    #[test]
    fn too_many_changes_are_said() {
        let (_d, root) = root();
        let (inside, entered) = channel::<()>();
        let (release, held) = channel::<()>();
        let (tx, rx) = channel();
        let _w = Watcher::start(&[(&root, true)], move |raw, _| {
            let _ = inside.send(());
            let _ = held.recv();
            if matches!(raw, Raw::Overflow) {
                let _ = tx.send(());
            }
        })
        .unwrap();
        std::fs::write(root.join("first"), b"x").unwrap();
        entered.recv_timeout(SOON).expect("an event");
        let long = "n".repeat(120);
        for k in 0..1000 {
            std::fs::write(root.join(format!("{long}{k}")), b"x").unwrap();
        }
        drop(release);
        rx.recv_timeout(SOON).expect("an overflow");
    }

    /// The watched folder deleted under a live watch: said, and the thread
    /// ends rather than spin.
    #[test]
    fn its_folder_deleted_is_said() {
        let (d, root) = root();
        let (w, rx) = heard(&root);
        std::fs::create_dir(root.join("in")).unwrap();
        d.close().unwrap();
        until(&rx, "failed");
        assert_eq!(rx.recv_timeout(SOON), Err(RecvTimeoutError::Disconnected));
        drop(w);
    }

    /// A folder inside the project renamed, written to under its new name,
    /// and deleted while watched: each is named, and neither is refused
    /// because of the watch.
    #[test]
    fn an_inner_folder_is_renamed_and_deleted() {
        let (_d, root) = root();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/f"), b"x").unwrap();
        let (_w, rx) = heard(&root);
        for _ in 0..20 {
            std::fs::rename(root.join("a"), root.join("c")).unwrap();
            until(&rx, &root.join("c").display().to_string());
            let f = root.join("c").join("b").join("f");
            std::fs::write(&f, b"y").unwrap();
            until(&rx, &f.display().to_string());
            std::fs::remove_dir_all(root.join("c")).unwrap();
            until(&rx, &root.join("c").display().to_string());
            std::fs::create_dir_all(root.join("a/b")).unwrap();
            std::fs::write(root.join("a/b/f"), b"x").unwrap();
            until(
                &rx,
                &root.join("a").join("b").join("f").display().to_string(),
            );
        }
    }

    /// The project folder moved while watched: the watch doesn't stop the
    /// move, and its drop ends.
    #[test]
    fn the_watched_folder_is_moved() {
        let (_d, top) = root();
        let project = top.join("p");
        std::fs::create_dir(&project).unwrap();
        let (w, rx) = heard(&project);
        std::fs::rename(&project, top.join("q")).unwrap();
        std::fs::write(top.join("q").join("f"), b"x").unwrap();
        until(&rx, &project.join("f").display().to_string());
        let t = Instant::now();
        drop(w);
        assert!(t.elapsed() < STOP_WAIT, "{:?}", t.elapsed());
        std::fs::remove_dir_all(top.join("q")).unwrap();
    }

    /// Paths far past 260 characters.
    #[test]
    fn long_paths_are_named() {
        let (_d, root) = root();
        let deep = (0..5).fold(root.clone(), |p, k| {
            p.join(format!("{k}{}", "d".repeat(90)))
        });
        std::fs::create_dir_all(&deep).unwrap();
        for watched in [&root, &deep] {
            let (_w, rx) = heard(watched);
            let f = deep.join("f.json");
            std::fs::write(&f, b"x").unwrap();
            until(&rx, &f.display().to_string());
        }
    }

    /// Through a drive letter `subst` made, and through a network share of
    /// this machine where there is one (it says when there isn't).
    #[test]
    fn subst_and_network_drives_are_watched() {
        let (d, root) = root();
        let plain = d.path();
        let subst = |args: &[&str]| std::process::Command::new("subst").args(args).status();
        let letter = ('G'..='Z')
            .map(|c| format!("{c}:"))
            .find(|l| !Path::new(&format!("{l}\\")).exists())
            .unwrap();
        assert!(
            subst(&[&letter, plain.to_str().unwrap()])
                .unwrap()
                .success()
        );
        let at = PathBuf::from(format!("{letter}\\"));
        let (w, rx) = heard(&at);
        std::fs::write(root.join("by_subst"), b"x").unwrap();
        until(&rx, &at.join("by_subst").display().to_string());
        drop(w);
        assert!(subst(&[&letter, "/d"]).unwrap().success());

        // `\\?\C:\x` is `\\localhost\C$\x`.
        let local = root.to_str().unwrap().trim_start_matches(r"\\?\");
        let share = PathBuf::from(format!(r"\\localhost\{}", local.replacen(':', "$", 1)));
        if !share.is_dir() {
            eprintln!("skipped: no share at {}", share.display());
            return;
        }
        let (_w, rx) = heard(&share);
        std::fs::write(root.join("by_share"), b"x").unwrap();
        until(&rx, &share.join("by_share").display().to_string());
    }

    /// A watch started and dropped 500 times leaves no handle behind. The
    /// other tests' handles come and go beside it, so half is allowed.
    #[test]
    fn restarts_leak_no_handles() {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
        let handles = || {
            let mut n = 0u32;
            // SAFETY: this process, and a count of its own.
            assert_ne!(
                unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) },
                0
            );
            n
        };
        let (_d, root) = root();
        let before = handles();
        for k in 0..500 {
            let (w, _rx) = heard(&root);
            std::fs::write(root.join("f"), k.to_string()).unwrap();
            drop(w);
        }
        let after = handles();
        assert!(after < before + 250, "{before} handles, then {after}");
    }

    /// A folder that isn't there is refused, with its path.
    #[test]
    fn a_missing_folder_is_refused() {
        let (_d, root) = root();
        let gone = root.join("gone");
        let e = Watcher::start(&[(&gone, true)], |_, _| {}).err().unwrap();
        assert!(e.contains("gone"), "{e}");
    }

    /// Records as Windows lays them out: aligned to four bytes, a name of
    /// odd length padded, the last one's offset 0.
    #[test]
    fn records_are_read_to_the_last() {
        let two = |a: char, b: char| a as u32 | (b as u32) << 16;
        let words = [
            20,
            1,
            6,
            two('a', 'b'),
            'c' as u32,
            0,
            3,
            4,
            two('d', 'e'),
            99,
        ];
        let got: Vec<String> = names(&words)
            .iter()
            .map(|n| String::from_utf16_lossy(n))
            .collect();
        assert_eq!(got, ["abc", "de"]);
        assert!(names(&[]).is_empty());
        assert!(names(&[0, 1, 400, 7]).is_empty(), "a name past the end");
    }
}
