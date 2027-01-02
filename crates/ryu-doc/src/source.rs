//! Where a project's files come from: the folder on disk, or a set of
//! files held in memory (a Git revision's, a snapshot). Paths are relative
//! to the project root, with `/`; the root itself is `""`.

use crate::error::{Code, Error, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::{DefaultHasher, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// What an entry of a folder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    /// Neither: a broken link, a socket.
    Other,
}

/// A project's files, read only.
pub trait Source {
    /// The entries of the folder `dir`, sorted by name; empty when there is
    /// no such folder.
    fn list(&self, dir: &str) -> Result<Vec<(String, Kind)>>;
    /// The bytes of the file at `path`, or `None` when there is none.
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>>;
    /// [`Source::read`], shared where the source holds them shared: an
    /// imported file of a hundred megabytes isn't copied for each frozen
    /// session or dry run.
    fn read_shared(&self, path: &str) -> Result<Option<Arc<[u8]>>> {
        Ok(self.read(path)?.map(Arc::from))
    }
    /// Whether the folder `dir` is there. Files in memory hold a folder
    /// only while some file lies in it (a capture session's deleted part
    /// is gone, its new one there, whatever the disk holds); on disk an
    /// empty folder is there too.
    fn is_dir(&self, dir: &str) -> Result<bool> {
        Ok(!self.list(dir)?.is_empty())
    }
    /// The project's folder on disk, when the source knows it: what a
    /// project's relative paths (a library's `../lib`) resolve against,
    /// never the process's working folder, which a Git hook sets to the
    /// repository's top (#1410). `None` for files in memory.
    fn root(&self) -> Option<std::path::PathBuf> {
        None
    }
}

/// `dir/name`, or `name` at the root.
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// The project folder on disk.
pub struct Folder<'a>(pub &'a Path);

impl Folder<'_> {
    fn path(&self, rel: &str) -> std::path::PathBuf {
        rel.split('/')
            .filter(|s| !s.is_empty())
            .fold(self.0.to_path_buf(), |p, s| p.join(s))
    }
}

impl Source for Folder<'_> {
    fn is_dir(&self, dir: &str) -> Result<bool> {
        Ok(self.path(dir).is_dir())
    }

    fn root(&self) -> Option<std::path::PathBuf> {
        Some(self.0.to_path_buf())
    }

    fn list(&self, dir: &str) -> Result<Vec<(String, Kind)>> {
        let path = self.path(dir);
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(Error::io(&path, &e)),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(&path, &e))?;
            // Links are followed, as the files they point at are read.
            let p = entry.path();
            let kind = if p.is_dir() {
                Kind::Dir
            } else if p.is_file() {
                Kind::File
            } else {
                Kind::Other
            };
            out.push((entry.file_name().to_string_lossy().into_owned(), kind));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    fn read(&self, rel: &str) -> Result<Option<Vec<u8>>> {
        let path = self.path(rel);
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            // A folder where a file should be reads as no file.
            Err(_) if path.is_dir() => Ok(None),
            Err(e) => Err(Error::io(&path, &e)),
        }
    }
}

/// The entries of folder `dir` among `files`' paths: a folder is every
/// path below it.
fn list_in<V>(files: &BTreeMap<String, V>, dir: &str) -> Vec<(String, Kind)> {
    let prefix = prefix_of(dir);
    let paths = files
        .range(prefix.clone()..)
        .map(|(p, _)| p.as_str())
        .take_while(|p| p.starts_with(&prefix));
    entries(paths, &prefix)
}

/// `dir/`, or nothing at the root.
fn prefix_of(dir: &str) -> String {
    if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    }
}

/// The entries of the folder `prefix` names among `paths`, sorted, each
/// under it.
fn entries<'a>(paths: impl Iterator<Item = &'a str>, prefix: &str) -> Vec<(String, Kind)> {
    let mut out: Vec<(String, Kind)> = Vec::new();
    for path in paths {
        let rest = &path[prefix.len()..];
        let entry = match rest.split_once('/') {
            Some((name, _)) => (name.to_owned(), Kind::Dir),
            None => (rest.to_owned(), Kind::File),
        };
        if out.last() != Some(&entry) {
            out.push(entry);
        }
    }
    // `a.json` sorts before `a/` among paths, not among names.
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Files in memory with a write's changes over them (ryueda 21.B,
/// #1126): a proposed project is read through this, not through a copy
/// of the session's whole snapshot (50,000 entries on ryueda's scale
/// board). `over` holds each changed path's new bytes, or `None` for a
/// deletion.
pub struct Overlay<'a> {
    pub base: &'a BTreeMap<String, Arc<[u8]>>,
    pub over: &'a BTreeMap<String, Option<Arc<[u8]>>>,
}

impl Source for Overlay<'_> {
    fn list(&self, dir: &str) -> Result<Vec<(String, Kind)>> {
        let prefix = prefix_of(dir);
        let mut changed = self
            .over
            .range(prefix.clone()..)
            .take_while(|(p, _)| p.starts_with(&prefix));
        if changed.next().is_none() {
            return Ok(list_in(self.base, dir));
        }
        // The base's paths less the changed, and the written.
        let mut paths: Vec<&str> = self
            .base
            .range(prefix.clone()..)
            .map(|(p, _)| p.as_str())
            .take_while(|p| p.starts_with(&prefix))
            .filter(|p| !self.over.contains_key(*p))
            .collect();
        paths.extend(
            self.over
                .range(prefix.clone()..)
                .take_while(|(p, _)| p.starts_with(&prefix))
                .filter(|(_, b)| b.is_some())
                .map(|(p, _)| p.as_str()),
        );
        paths.sort_unstable();
        Ok(entries(paths.into_iter(), &prefix))
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.read_shared(path)?.map(|b| b.to_vec()))
    }

    fn read_shared(&self, path: &str) -> Result<Option<Arc<[u8]>>> {
        Ok(match self.over.get(path) {
            Some(b) => b.clone(),
            None => self.base.get(path).cloned(),
        })
    }
}

/// Files in memory, by path: a folder is every path below it.
impl Source for BTreeMap<String, Vec<u8>> {
    fn list(&self, dir: &str) -> Result<Vec<(String, Kind)>> {
        Ok(list_in(self, dir))
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.get(path).cloned())
    }
}

/// A source behind an `Arc`, read as itself: a session's snapshot is
/// shared.
impl<S: Source + ?Sized> Source for Arc<S> {
    fn list(&self, dir: &str) -> Result<Vec<(String, Kind)>> {
        (**self).list(dir)
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        (**self).read(path)
    }

    fn read_shared(&self, path: &str) -> Result<Option<Arc<[u8]>>> {
        (**self).read_shared(path)
    }

    fn is_dir(&self, dir: &str) -> Result<bool> {
        (**self).is_dir(dir)
    }

    fn root(&self) -> Option<std::path::PathBuf> {
        (**self).root()
    }
}

/// Files in memory, shared: a session's snapshot, read without copying.
impl Source for BTreeMap<String, Arc<[u8]>> {
    fn list(&self, dir: &str) -> Result<Vec<(String, Kind)>> {
        Ok(list_in(self, dir))
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.get(path).map(|b| b.to_vec()))
    }

    fn read_shared(&self, path: &str) -> Result<Option<Arc<[u8]>>> {
        Ok(self.get(path).cloned())
    }
}

/// Files that don't know where their project is (a session's snapshot, a
/// commit's), with its folder: what [`Source::root`] says of them, so
/// nothing resolves against the process's own folder (#2270). Every
/// other answer is the files'.
#[derive(Clone, Copy)]
pub struct Rooted<'a> {
    pub root: &'a Path,
    pub files: &'a dyn Source,
}

impl Source for Rooted<'_> {
    fn list(&self, dir: &str) -> Result<Vec<(String, Kind)>> {
        self.files.list(dir)
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        self.files.read(path)
    }

    fn read_shared(&self, path: &str) -> Result<Option<Arc<[u8]>>> {
        self.files.read_shared(path)
    }

    fn is_dir(&self, dir: &str) -> Result<bool> {
        self.files.is_dir(dir)
    }

    fn root(&self) -> Option<std::path::PathBuf> {
        Some(self.root.to_path_buf())
    }
}

/// The name of the temporary file [`write_atomic`] writes `name` through,
/// beside it: `.<name>.tmp`.
pub fn temporary_name(name: &str) -> String {
    format!(".{name}.tmp")
}

/// Whether a file named `name` (no folder) is one of [`write_atomic`]'s
/// temporaries: `.<something>.tmp`. Readers never take one for a file;
/// it is renamed away, or removed, the moment its write ends (#1279).
pub fn is_temporary(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|n| n.strip_suffix(".tmp"))
        .is_some_and(|inner| !inner.is_empty())
}

/// Writes `contents` to `path` so that readers see the old file or the new
/// one, never a mix: a temporary file in the same folder, then a rename.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    let bytes = contents.as_ref();
    atomic(path, |f| f.write_all(bytes), |_| Ok(Print::of(bytes)))
}

/// [`write_atomic`] for contents `write` streams into the temporary file,
/// so they never have to be held whole: synced and renamed into place
/// once `write` succeeds (or renamed, and synced behind on a thread of its
/// own, once [`defer_syncs`] was called), removed if it fails. Gives what
/// `write` gave.
pub fn write_atomic_with<T>(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<T>,
) -> Result<T> {
    atomic(path, write, Print::of_file)
}

/// [`write_atomic_with`], `print` giving the [`Print`] of the temporary
/// file it is given, asked only where that is kept ([`keeps_made`]).
fn atomic<T>(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<T>,
    print: impl FnOnce(&Path) -> std::io::Result<Print>,
) -> Result<T> {
    let dir = path.parent().expect("a file path has a parent");
    fs::create_dir_all(dir).map_err(|e| Error::io(dir, &e))?;
    let name = path.file_name().expect("a file path has a name");
    let tmp = dir.join(temporary_name(&name.to_string_lossy()));
    let deferred = SYNCER.get().copied();
    let run = || -> std::io::Result<(T, Option<Print>)> {
        let mut f = fs::File::create(&tmp)?;
        let made = write(&mut f)?;
        if deferred.is_none() {
            f.sync_all()?;
        }
        drop(f);
        let after = keeps_made(path).then(|| print(&tmp)).transpose()?;
        Ok((made, after))
    };
    let (made, after) = run()
        .map_err(|e| Error::io(path, &e))
        // Last, so what somebody saves meanwhile is seen (#2747).
        .and_then(|done| keep_found(path).map(|()| done))
        .and_then(|done| match fs::rename(&tmp, path) {
            Ok(()) => Ok(done),
            Err(e) => Err(Error::io(path, &e)),
        })
        .inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })?;
    note(path, after);
    if let Some(s) = deferred {
        s.queue(path);
    }
    Ok(made)
}

/// A thread that syncs what [`write_atomic`] renamed into place once a
/// daemon defers syncs ([`defer_syncs`]). On ext4 a synced write waits for
/// the whole journal, including every other write the file system has
/// queued (a cold rebuild's cache entries), so an edit's answer waited
/// seconds on writes that weren't its own (issue #270, from #235).
struct Syncer {
    state: Mutex<SyncState>,
    work: Condvar,
    idle: Condvar,
}

#[derive(Default)]
struct SyncState {
    queue: BTreeSet<PathBuf>,
    /// The batch being synced, shared with the sync thread, so
    /// [`pending_syncs_under`] counts files in flight too.
    running: Arc<BTreeSet<PathBuf>>,
    busy: bool,
    stats: SyncStats,
    /// Batches holding the queue ([`hold_syncs`]): while any does, nothing
    /// drains unless a [`flush_syncs`] waits.
    held: usize,
    /// [`flush_syncs`] calls waiting: they drain the queue, held or not.
    flushing: usize,
}

/// What the deferred syncer has done since [`defer_syncs`] (#1050):
/// batches, files, the time spent syncing them, and the longest batch and
/// file, so a daemon's timings show whether a slow write waited on it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SyncStats {
    pub batches: u64,
    pub files: u64,
    pub total: std::time::Duration,
    pub longest_batch: std::time::Duration,
    pub longest_file: std::time::Duration,
}

/// [`SyncStats`] so far; all zero when syncs aren't deferred.
pub fn sync_stats() -> SyncStats {
    SYNCER.get().map_or_else(SyncStats::default, |s| {
        s.state.lock().unwrap_or_else(|p| p.into_inner()).stats
    })
}

static SYNCER: OnceLock<&'static Syncer> = OnceLock::new();

/// From now on [`write_atomic`] renames its file into place before it is
/// synced and leaves the sync to a thread of its own, so no write waits on
/// the file system's other writeback. A crash then loses only writes not
/// yet synced, and never tears a file: a rename leaves the old file or the
/// new one. A daemon calls it once, and [`flush_syncs`] before it exits.
pub fn defer_syncs() {
    SYNCER.get_or_init(|| {
        let s: &'static Syncer = Box::leak(Box::new(Syncer {
            state: Mutex::new(SyncState::default()),
            work: Condvar::new(),
            idle: Condvar::new(),
        }));
        std::thread::Builder::new()
            .name("ryu-sync".into())
            .spawn(move || s.run())
            .expect("a thread for syncs");
        s
    });
}

/// Whether [`defer_syncs`] was called: [`write_atomic`] then waits on no
/// disk, and many files are as well written each on its own.
pub fn defers_syncs() -> bool {
    SYNCER.get().is_some()
}

/// Waits until every sync queued so far is done (at once when syncs
/// aren't deferred), a held batch's too.
pub fn flush_syncs() {
    if let Some(s) = SYNCER.get() {
        let mut st = s.state.lock().unwrap_or_else(|p| p.into_inner());
        st.flushing += 1;
        s.work.notify_one();
        while !st.queue.is_empty() || st.busy {
            st = s.idle.wait(st).unwrap_or_else(|p| p.into_inner());
        }
        st.flushing -= 1;
    }
}

/// A batch of writes whose syncs wait until it ends ([`hold_syncs`]).
#[must_use = "the syncs are held only while the hold lives"]
pub struct SyncHold {
    on: bool,
}

/// Holds the deferred syncs while a batch of writes is made: they are
/// queued, not drained, until the returned hold is dropped (a panic's
/// unwinding included), so the sync thread's flushes never run beside
/// the batch's writes. On NTFS they stalled them: a 100,000-file import
/// took 270 s where the same files written, then flushed, took 90
/// (#1192). Nothing is less durable: [`flush_syncs`] still waits for
/// every one, held or not. Nothing when syncs aren't deferred.
pub fn hold_syncs() -> SyncHold {
    let Some(s) = SYNCER.get() else {
        return SyncHold { on: false };
    };
    s.state.lock().unwrap_or_else(|p| p.into_inner()).held += 1;
    SyncHold { on: true }
}

impl Drop for SyncHold {
    fn drop(&mut self) {
        if let (true, Some(s)) = (self.on, SYNCER.get()) {
            let mut st = s.state.lock().unwrap_or_else(|p| p.into_inner());
            st.held -= 1;
            s.work.notify_one();
        }
    }
}

/// The syncs queued or running.
pub fn pending_syncs() -> usize {
    SYNCER.get().map_or(0, |s| {
        let st = s.state.lock().unwrap_or_else(|p| p.into_inner());
        st.queue.len() + usize::from(st.busy)
    })
}

/// The syncs queued or running for files at or under `dir`: what a
/// caller's own writes still wait on, whatever else the process writes
/// (#1270).
pub fn pending_syncs_under(dir: &Path) -> usize {
    SYNCER.get().map_or(0, |s| {
        let st = s.state.lock().unwrap_or_else(|p| p.into_inner());
        st.queue
            .iter()
            .chain(st.running.iter())
            .filter(|p| p.starts_with(dir))
            .count()
    })
}

/// One file's sync in a [`Syncer`] batch. On macOS `sync_all` is
/// `F_FULLFSYNC`, which flushes the whole drive's cache each time: a batch
/// of 100,000 files took over four minutes (#1044). There a plain `fsync`
/// hands each file to the drive, and the batch ends with one
/// `F_FULLFSYNC`, so the batch is as durable as before once it is done.
/// Elsewhere it is `sync_all`.
fn sync_one(f: &fs::File) -> std::io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn fsync(fd: std::os::raw::c_int) -> std::os::raw::c_int;
        }
        // SAFETY: `f` holds the descriptor open for the call.
        if unsafe { fsync(f.as_raw_fd()) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(target_vendor = "apple"))]
    f.sync_all()
}

/// What [`write_batch`] did: the files it wrote, and the barriers it
/// waited on (on Linux one `syncfs` per file system per phase; on macOS
/// one `F_FULLFSYNC` per phase; on Windows none, each file flushed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Batch {
    pub files: usize,
    pub barriers: usize,
}

/// The first failure in path order, so the answer doesn't depend on which
/// thread got there first.
type First = Mutex<Option<(PathBuf, Error)>>;

fn fail_first(first: &First, p: &Path, e: Error) {
    let mut f = first.lock().unwrap_or_else(|x| x.into_inner());
    if f.as_ref().is_none_or(|(q, _)| p < q.as_path()) {
        *f = Some((p.to_path_buf(), e));
    }
}

fn take_first(first: &First) -> Option<Error> {
    first
        .lock()
        .unwrap_or_else(|x| x.into_inner())
        .take()
        .map(|(_, e)| e)
}

/// Writes many files so each is seen old or new, never torn, and every one
/// is durable when this returns, waiting on the disk per phase rather than
/// per file (#847: an import's 8,002 fsyncs took 7–31 s on a shared VM
/// disk). Every temporary is written (on up to sixteen threads), then
/// synced together, then renamed into place, then their folders synced
/// together. A crash before the renames leaves only temporaries, which
/// readers skip ([`is_temporary`]). A failure while writing or syncing the
/// temporaries removes them all and renames nothing; a failure while
/// renaming leaves the files renamed before it in place, each whole.
/// Either way the error is the first path's, in path order. Under a daemon
/// that defers syncs ([`defer_syncs`]) each file is [`write_atomic`]'s,
/// under [`hold_syncs`], as before.
pub fn write_batch(files: &[(PathBuf, &[u8])]) -> Result<Batch> {
    plan_writes(files.iter().map(|(p, _)| p.clone()));
    if SYNCER.get().is_some() {
        let _hold = hold_syncs();
        for (p, b) in files {
            write_atomic(p, b)?;
        }
        return Ok(Batch {
            files: files.len(),
            barriers: 0,
        });
    }
    let tmp = |p: &Path| {
        let name = p.file_name().expect("a file path has a name");
        p.parent()
            .expect("a file path has a parent")
            .join(temporary_name(&name.to_string_lossy()))
    };
    let first: First = Mutex::new(None);
    let clean = || {
        for (p, _) in files {
            let _ = fs::remove_file(tmp(p));
        }
    };
    // 1: the temporaries.
    in_parallel(files, |(p, b)| {
        let dir = p.parent().expect("a file path has a parent");
        if let Err(e) = fs::create_dir_all(dir) {
            return fail_first(&first, p, Error::io(dir, &e));
        }
        if let Err(e) = fs::write(tmp(p), b) {
            fail_first(&first, p, Error::io(p, &e));
        }
    });
    if let Some(e) = take_first(&first) {
        clean();
        return Err(e);
    }
    // 2: the temporaries' contents durable, together.
    let temps: Vec<PathBuf> = files.iter().map(|(p, _)| tmp(p)).collect();
    let mut barriers = match barrier(&temps, false) {
        Ok(n) => n,
        Err(e) => {
            clean();
            return Err(e);
        }
    };
    // 3: into place.
    let kept = Mutex::new(BTreeSet::new());
    in_parallel(files, |(p, _)| {
        let placed =
            keep_found(p).and_then(|()| fs::rename(tmp(p), p).map_err(|e| Error::io(p, &e)));
        if let Err(e) = placed {
            let _ = fs::remove_file(tmp(p));
            kept.lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(p.clone());
            fail_first(&first, p, e);
        }
    });
    let kept = kept.into_inner().unwrap_or_else(|p| p.into_inner());
    for (p, b) in files.iter().filter(|(p, _)| !kept.contains(p)) {
        note(p, keeps_made(p).then(|| Print::of(b)));
    }
    if let Some(e) = take_first(&first) {
        return Err(e);
    }
    // 4: the folders' entries for the renames, together.
    let dirs: Vec<PathBuf> = files
        .iter()
        .filter_map(|(p, _)| p.parent().map(Path::to_path_buf))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    barriers += barrier(&dirs, true)?;
    Ok(Batch {
        files: files.len(),
        barriers,
    })
}

/// Makes `paths` (files, or folders when `dirs`) durable together, and
/// gives the barriers waited on. Linux: one `syncfs` per file system they
/// are on.
#[cfg(target_os = "linux")]
fn barrier(paths: &[PathBuf], _dirs: bool) -> Result<usize> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    unsafe extern "C" {
        fn syncfs(fd: std::os::raw::c_int) -> std::os::raw::c_int;
    }
    let mut one_each: BTreeMap<u64, &PathBuf> = BTreeMap::new();
    for p in paths {
        let m = fs::metadata(p).map_err(|e| Error::io(p, &e))?;
        one_each.entry(m.dev()).or_insert(p);
    }
    for p in one_each.values() {
        let f = fs::File::open(p).map_err(|e| Error::io(p, &e))?;
        // SAFETY: `syncfs` takes any open descriptor, and `f` holds it
        // open for the call.
        if unsafe { syncfs(f.as_raw_fd()) } != 0 {
            return Err(Error::io(p, &std::io::Error::last_os_error()));
        }
    }
    Ok(one_each.len())
}

/// Elsewhere each is synced on its own (`sync_one`, on up to sixteen
/// threads); on macOS the phase ends with one `F_FULLFSYNC` (#1044).
/// Windows has no folder sync.
#[cfg(not(target_os = "linux"))]
fn barrier(paths: &[PathBuf], dirs: bool) -> Result<usize> {
    if dirs && cfg!(windows) {
        return Ok(0);
    }
    let first: Mutex<Option<Error>> = Mutex::new(None);
    in_parallel(paths, |p| {
        let opened = if dirs {
            fs::File::open(p)
        } else {
            // Write access, which Windows' FlushFileBuffers needs.
            fs::OpenOptions::new().write(true).open(p)
        };
        if let Err(e) = opened.and_then(|f| sync_one(&f)) {
            first
                .lock()
                .unwrap_or_else(|x| x.into_inner())
                .get_or_insert(Error::io(p, &e));
        }
    });
    if let Some(e) = first.into_inner().unwrap_or_else(|x| x.into_inner()) {
        return Err(e);
    }
    #[cfg(target_vendor = "apple")]
    if let Some(p) = paths.first() {
        fs::File::open(p)
            .and_then(|f| f.sync_all())
            .map_err(|e| Error::io(p, &e))?;
        return Ok(1);
    }
    Ok(0)
}

/// Threads [`Syncer`] syncs a batch on at most.
const SYNC_THREADS: usize = 16;

/// Runs `f` on each of `items`, on up to [`SYNC_THREADS`] threads.
fn in_parallel<T: Sync>(items: &[T], f: impl Fn(&T) + Sync) {
    let per = items.len().div_ceil(SYNC_THREADS).max(1);
    std::thread::scope(|s| {
        for chunk in items.chunks(per) {
            let f = &f;
            s.spawn(move || chunk.iter().for_each(f));
        }
    });
}

impl Syncer {
    fn queue(&self, path: &Path) {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        st.queue.insert(path.to_path_buf());
        // A held batch's syncs wait for its end, which wakes the thread.
        if st.held == 0 {
            self.work.notify_one();
        }
    }

    fn run(&self) {
        loop {
            let batch = {
                let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
                while st.queue.is_empty() || (st.held > 0 && st.flushing == 0) {
                    st.busy = false;
                    self.idle.notify_all();
                    st = self.work.wait(st).unwrap_or_else(|p| p.into_inner());
                }
                st.busy = true;
                let batch = Arc::new(std::mem::take(&mut st.queue));
                st.running = Arc::clone(&batch);
                batch
            };
            let dirs: BTreeSet<PathBuf> = batch
                .iter()
                .filter_map(|p| p.parent().map(Path::to_path_buf))
                .collect();
            // Side by side: a journalling file system (ext4) commits syncs
            // that wait together once, where one after another each waits
            // for a commit of its own.
            let files: Vec<&PathBuf> = batch.iter().collect();
            let began = std::time::Instant::now();
            let longest = Mutex::new(std::time::Duration::ZERO);
            in_parallel(&files, |path| {
                let t = std::time::Instant::now();
                // Write access, which Windows' FlushFileBuffers needs;
                // nothing is truncated. A file removed since needs nothing.
                if let Ok(f) = fs::OpenOptions::new().write(true).open(path) {
                    let _ = sync_one(&f);
                }
                let took = t.elapsed();
                let mut l = longest.lock().unwrap_or_else(|p| p.into_inner());
                *l = (*l).max(took);
            });
            // The folders' entries for the renames; Windows has no such sync.
            #[cfg(unix)]
            {
                let dirs: Vec<&PathBuf> = dirs.iter().collect();
                in_parallel(&dirs, |d| {
                    if let Ok(f) = fs::File::open(d) {
                        let _ = sync_one(&f);
                    }
                });
            }
            #[cfg(not(unix))]
            drop(dirs);
            // macOS: the batch's data is with the drive; one flush of the
            // drive's cache makes all of it durable at once (#1044).
            #[cfg(target_vendor = "apple")]
            if let Some(f) = batch.iter().find_map(|p| fs::File::open(p).ok()) {
                let _ = f.sync_all();
            }
            let took = began.elapsed();
            let longest_file = longest.into_inner().unwrap_or_else(|p| p.into_inner());
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let stats = &mut st.stats;
            stats.batches += 1;
            stats.files += files.len() as u64;
            stats.total += took;
            stats.longest_batch = stats.longest_batch.max(took);
            stats.longest_file = stats.longest_file.max(longest_file);
            st.running = Arc::default();
        }
    }
}

/// Paths this process wrote or removed, not yet taken by a session's
/// watch. A daemon must see its own writes whatever file events say:
/// FSEvents can hand a marker's event over before a file's (issue #263).
static WRITTEN: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Whether anything takes the notes: a process with no watch (the CLI in
/// process, ryueda's and ryudfm's daemons) keeps none.
static NOTING: AtomicBool = AtomicBool::new(false);

/// From now on this process notes the paths it writes or removes, for
/// [`take_written`]: a session's watch calls it as it starts.
pub fn note_writes() {
    NOTING.store(true, Ordering::Relaxed);
}

/// Notes that this process removed `path`, a file or a folder, if anything
/// takes the notes ([`note_writes`]). A file is written only by this
/// module, which notes it with what it wrote.
pub fn note_removed(path: &Path) {
    note(path, None);
}

/// Whether the [`Print`] of what a request writes to `path` is kept: only
/// for a file under the project whose request is followed, or judged by
/// what it read ([`expect_under`]), and whose files' contents are kept,
/// never for one elsewhere (a cache's, an export's).
fn keeps_made(path: &Path) -> bool {
    if EXPECTS.load(Ordering::Relaxed) && expected(path, |_| ()).is_some() {
        return true;
    }
    if !TRACKS.load(Ordering::Relaxed) || !KEEPS.load(Ordering::Relaxed) {
        return false;
    }
    let tracked = {
        let t = TRACKING.lock().unwrap_or_else(|p| p.into_inner());
        t.iter().any(|t| path.starts_with(&t.root))
    };
    let k = KEEPING.lock().unwrap_or_else(|p| p.into_inner());
    let kept = |k: &Keeping| k.roots.iter().any(|r| path.starts_with(r));
    tracked && k.as_ref().is_some_and(kept)
}

/// What tells whether a file still holds what was written to it: its
/// length and a hash, so no file is held whole for it. Good within this
/// process only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Print {
    len: u64,
    hash: u64,
}

impl Print {
    /// How much is read and hashed at once.
    const PIECE: usize = 1 << 16;

    pub fn of(bytes: &[u8]) -> Print {
        Self::of_read(bytes).expect("bytes in memory read")
    }

    fn of_file(path: &Path) -> std::io::Result<Print> {
        Self::of_read(fs::File::open(path)?)
    }

    fn of_read(mut from: impl Read) -> std::io::Result<Print> {
        let (mut len, mut h) = (0, DefaultHasher::new());
        let mut piece = Vec::with_capacity(Self::PIECE);
        loop {
            piece.clear();
            let next = from.by_ref().take(Self::PIECE as u64);
            let n = { next }.read_to_end(&mut piece)?;
            if n == 0 {
                let hash = h.finish();
                return Ok(Print { len, hash });
            }
            h.write(&piece);
            len += n as u64;
        }
    }
}

/// Notes that this process wrote `path`, with the print of what it wrote
/// where that is kept, or removed it.
fn note(path: &Path, after: Option<Print>) {
    if TRACKS.load(Ordering::Relaxed) {
        let mut t = TRACKING.lock().unwrap_or_else(|p| p.into_inner());
        for t in t.iter_mut().filter(|t| path.starts_with(&t.root)) {
            t.planned.remove(path);
            t.written.insert(path.to_path_buf(), after);
        }
    }
    if EXPECTS.load(Ordering::Relaxed) {
        expected(path, |e| e.made.insert(path.to_path_buf(), after));
    }
    if NOTING.load(Ordering::Relaxed) {
        WRITTEN
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(path.to_path_buf());
    }
    #[cfg(any(test, feature = "testing"))]
    crate::testing::stop_after(path);
}

/// The files a request wrote or removed, each with the print of
/// what it wrote last, whatever the disk holds by now: `None` for one it removed, and for
/// every one unless its folder's files are kept ([`keep_found_under`]).
pub type Made = BTreeMap<PathBuf, Option<Print>>;

/// What one request has written under `root`, and what it still means to.
struct Tracked {
    root: PathBuf,
    written: Made,
    planned: BTreeSet<PathBuf>,
}

static TRACKING: Mutex<Vec<Tracked>> = Mutex::new(Vec::new());
/// Whether any request is tracked: other writes pay nothing.
static TRACKS: AtomicBool = AtomicBool::new(false);

/// Follows what this process writes and removes under a folder while a
/// request runs, so a panic partway through a write can say which files
/// were written and which weren't (#2662).
pub struct Tracking(PathBuf);

impl Tracking {
    /// Follows `root` until [`Self::end`] or a drop.
    pub fn begin(root: &Path) -> Tracking {
        let mut t = TRACKING.lock().unwrap_or_else(|p| p.into_inner());
        t.push(Tracked {
            root: root.to_path_buf(),
            written: Made::new(),
            planned: BTreeSet::new(),
        });
        TRACKS.store(true, Ordering::Relaxed);
        Tracking(root.to_path_buf())
    }

    /// The files written or removed, and those planned ([`plan_writes`])
    /// and never reached.
    pub fn end(self) -> (Made, BTreeSet<PathBuf>) {
        self.take().unwrap_or_default()
    }

    fn take(&self) -> Option<(Made, BTreeSet<PathBuf>)> {
        let mut t = TRACKING.lock().unwrap_or_else(|p| p.into_inner());
        let i = t.iter().rposition(|t| t.root == self.0)?;
        let t0 = t.remove(i);
        TRACKS.store(!t.is_empty(), Ordering::Relaxed);
        Some((t0.written, t0.planned))
    }
}

impl Drop for Tracking {
    fn drop(&mut self) {
        self.take();
    }
}

/// Says which files a write of several is about to write or remove, for a
/// request [`Tracking`] follows: called before the first of them.
pub fn plan_writes(paths: impl IntoIterator<Item = PathBuf>) {
    if !TRACKS.load(Ordering::Relaxed) {
        return;
    }
    let paths: Vec<PathBuf> = paths.into_iter().collect();
    let mut t = TRACKING.lock().unwrap_or_else(|p| p.into_inner());
    for t in t.iter_mut() {
        let here = paths.iter().filter(|p| p.starts_with(&t.root));
        t.planned.extend(here.cloned());
    }
}

/// Takes the noted paths at or under any of `roots`, leaving the rest
/// (sessions of other projects in this process take their own).
pub fn take_written(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut w = WRITTEN.lock().unwrap_or_else(|p| p.into_inner());
    let taken: Vec<PathBuf> = w
        .iter()
        .filter(|p| roots.iter().any(|r| p.starts_with(r)))
        .cloned()
        .collect();
    for p in &taken {
        w.remove(p);
    }
    taken
}

/// What a file held on disk just before this process first wrote or
/// removed it, `None` when there was no file: by path, for [`take_found`].
pub type Found = BTreeMap<PathBuf, Option<Arc<[u8]>>>;

/// The folders whose files' contents are kept before this process writes
/// or removes them ([`keep_found_under`]), and what was kept.
#[derive(Default)]
struct Keeping {
    roots: Vec<PathBuf>,
    found: Found,
}

static KEEPING: Mutex<Option<Keeping>> = Mutex::new(None);
/// Whether any folder is kept: writes outside a daemon's request pay
/// nothing.
static KEEPS: AtomicBool = AtomicBool::new(false);

/// From now until [`take_found`], each file under `root` this process
/// writes ([`write_atomic`]) or removes ([`remove_file`]) has its bytes
/// read first, once: what a daemon's undo puts back is what the disk
/// held, even when its stamps missed another process's write just before
/// the request (#1373: FSEvents can name it after the request's marker).
/// Starts afresh for `root`.
pub fn keep_found_under(root: &Path) {
    let mut k = KEEPING.lock().unwrap_or_else(|p| p.into_inner());
    let k = k.get_or_insert_with(Keeping::default);
    k.found.retain(|p, _| !p.starts_with(root));
    if !k.roots.iter().any(|r| r == root) {
        k.roots.push(root.to_path_buf());
    }
    KEEPS.store(true, Ordering::Relaxed);
}

/// Whether `root`'s files are being kept now ([`keep_found_under`]).
pub fn keeping(root: &Path) -> bool {
    let k = KEEPING.lock().unwrap_or_else(|p| p.into_inner());
    k.as_ref()
        .is_some_and(|k| k.roots.iter().any(|r| r == root))
}

/// Stops keeping `root`'s files and gives what was kept of them. What was
/// expected of them ([`expect_under`]) goes too.
pub fn take_found(root: &Path) -> Found {
    take_expected(root);
    let mut k = KEEPING.lock().unwrap_or_else(|p| p.into_inner());
    let Some(k) = k.as_mut() else {
        return Found::new();
    };
    k.roots.retain(|r| r != root);
    let (taken, rest): (Found, Found) = std::mem::take(&mut k.found)
        .into_iter()
        .partition(|(p, _)| p.starts_with(root));
    k.found = rest;
    KEEPS.store(!k.roots.is_empty(), Ordering::Relaxed);
    taken
}

/// The file at `path`, shared, read straight to where it stays: reading it
/// and then sharing it would hold it twice for a moment.
fn read_once(path: &Path) -> std::io::Result<Arc<[u8]>> {
    let mut f = fs::File::open(path)?;
    let len = usize::try_from(f.metadata()?.len()).map_err(std::io::Error::other)?;
    let mut bytes: Arc<[u8]> = std::iter::repeat_n(0, len).collect();
    let into = Arc::get_mut(&mut bytes).expect("not shared yet");
    // Its length changed meanwhile: read as it is.
    if f.read_exact(into).is_err() || f.read(&mut [0])? != 0 {
        return fs::read(path).map(Arc::from);
    }
    Ok(bytes)
}

/// What a request read, which its writes are judged by.
struct Expect {
    root: PathBuf,
    files: Arc<BTreeMap<String, Arc<[u8]>>>,
    tracks: Box<dyn Fn(&str) -> bool + Send>,
    /// What it wrote or removed itself.
    made: Made,
    /// The first file somebody else changed since it was read.
    changed: Option<PathBuf>,
}

static EXPECTED: Mutex<Vec<Expect>> = Mutex::new(Vec::new());
/// Whether any request is judged so: other writes pay nothing.
static EXPECTS: AtomicBool = AtomicBool::new(false);

/// [`keep_found_under`], and each file `tracks` says is the project's is
/// replaced or removed only while it still holds what the request read,
/// `files` (by relative path), or what the request itself wrote (#2747).
/// The first that doesn't is left as it is and fails its write, as does
/// every later write of the project's files; [`changed_under`] then names
/// it, and [`put_back`] takes back what was written before it.
///
/// Between the look and the rename there is still a moment, some tens of
/// microseconds (a tenth of a millisecond at times), in which a save is
/// lost: no system replaces a file only if it holds given bytes.
pub fn expect_under(
    root: &Path,
    files: Arc<BTreeMap<String, Arc<[u8]>>>,
    tracks: impl Fn(&str) -> bool + Send + 'static,
) {
    keep_found_under(root);
    let mut e = EXPECTED.lock().unwrap_or_else(|p| p.into_inner());
    e.retain(|e| e.root != root);
    e.push(Expect {
        root: root.to_path_buf(),
        files,
        tracks: Box::new(tracks),
        made: Made::new(),
        changed: None,
    });
    EXPECTS.store(true, Ordering::Relaxed);
}

/// Adds `files` (by relative path) to what the request under `root` read,
/// if it is judged by that ([`expect_under`]): a session too large to hold
/// its whole map across a request says what it read of each file as it is
/// about to write it.
pub fn expect_also(root: &Path, files: impl IntoIterator<Item = (String, Arc<[u8]>)>) {
    let mut e = EXPECTED.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(e) = e.iter_mut().find(|e| e.root == root) {
        Arc::make_mut(&mut e.files).extend(files);
    }
}

/// The file somebody else changed since the request under `root` read it,
/// if a write met one.
pub fn changed_under(root: &Path) -> Option<PathBuf> {
    let e = EXPECTED.lock().unwrap_or_else(|p| p.into_inner());
    e.iter().find(|e| e.root == root)?.changed.clone()
}

fn take_expected(root: &Path) -> Option<Expect> {
    let mut e = EXPECTED.lock().unwrap_or_else(|p| p.into_inner());
    let i = e.iter().position(|e| e.root == root)?;
    let taken = e.remove(i);
    EXPECTS.store(!e.is_empty(), Ordering::Relaxed);
    Some(taken)
}

/// What `f` gives of the request `path` is judged by, if any.
fn expected<T>(path: &Path, f: impl FnOnce(&mut Expect) -> T) -> Option<T> {
    let mut e = EXPECTED.lock().unwrap_or_else(|p| p.into_inner());
    e.iter_mut().find(|e| path.starts_with(&e.root)).map(f)
}

/// Takes back what a request judged by what it read ([`expect_under`])
/// wrote and removed under `root`, and stops judging it. A file somebody
/// has saved since is theirs and stays. The first failure is the error,
/// the other files still put back; else the paths put back.
pub fn put_back(root: &Path) -> Result<Vec<PathBuf>> {
    let made = take_expected(root).map(|e| e.made).unwrap_or_default();
    let mut first = Ok(());
    let mut back = Vec::new();
    for (path, was) in take_found(root) {
        let ours = match made.get(&path) {
            None => continue,
            Some(Some(print)) => Print::of_file(&path).is_ok_and(|now| now == *print),
            Some(None) => fs::symlink_metadata(&path).is_err(),
        };
        if !ours {
            continue;
        }
        let done = match was {
            Some(bytes) => write_atomic(&path, bytes),
            None => remove_file(&path).map(|()| {
                // The folders its write made, but none at the top.
                let mut dir = path.parent();
                while let Some(d) = dir.filter(|d| d.parent().is_some_and(|p| p != root)) {
                    if !d.starts_with(root) || fs::remove_dir(d).is_err() {
                        break;
                    }
                    dir = d.parent();
                }
            }),
        };
        if first.is_ok() {
            first = done;
        }
        back.push(path);
    }
    // Followed no more: nothing of the request is left written.
    if TRACKS.load(Ordering::Relaxed) {
        let mut t = TRACKING.lock().unwrap_or_else(|p| p.into_inner());
        for t in t.iter_mut().filter(|t| t.root == root) {
            t.written.clear();
            t.planned.clear();
        }
    }
    first.map(|()| back)
}

/// Whether `path` holds exactly `bytes`, read a piece at a time.
fn holds(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    let mut f = fs::File::open(path)?;
    if f.metadata()?.len() != bytes.len() as u64 {
        return Ok(false);
    }
    let mut piece = vec![0; Print::PIECE.min(bytes.len().max(1))];
    let mut rest = bytes;
    loop {
        let n = f.read(&mut piece)?;
        if n == 0 {
            return Ok(rest.is_empty());
        }
        if !rest.starts_with(&piece[..n]) {
            return Ok(false);
        }
        rest = &rest[n..];
    }
}

/// Keeps what `path` holds before it is first written or removed, if a
/// folder it is under is kept. A file that can't be read is left out:
/// the write that follows says why, or the record keeps what the stamps
/// said. [`note_removed`]'s callers call it before they remove a file.
/// Fails, and the file must be left, when it isn't what the request read
/// ([`expect_under`]).
pub fn keep_found(path: &Path) -> Result<()> {
    if !KEEPS.load(Ordering::Relaxed) {
        return Ok(());
    }
    #[cfg(any(test, feature = "testing"))]
    crate::testing::save_before(path);
    // What the disk must hold: what the request wrote, or else read.
    let judged = expected(path, |e| {
        let rel = relative(&e.root, path);
        (e.tracks)(&rel).then(|| {
            let made = e.made.get(path).copied();
            (e.changed.clone(), made, e.files.get(&rel).cloned())
        })
    });
    let read = match judged.flatten() {
        Some((Some(changed), ..)) => return Err(changed_since(&changed)),
        Some((None, Some(made), _)) => {
            let now = match Print::of_file(path) {
                Ok(p) => Some(p),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return Ok(()),
            };
            if now != made {
                return Err(found_changed(path));
            }
            return Ok(());
        }
        Some((None, None, read)) => {
            let same = match (holds(path, read.as_deref().unwrap_or_default()), &read) {
                (Ok(same), Some(_)) => same,
                (Ok(_), None) => false,
                (Err(e), _) if e.kind() == std::io::ErrorKind::NotFound => read.is_none(),
                (Err(_), _) => return Ok(()),
            };
            if !same {
                return Err(found_changed(path));
            }
            Some(read)
        }
        None => None,
    };
    {
        let k = KEEPING.lock().unwrap_or_else(|p| p.into_inner());
        let Some(k) = k.as_ref() else { return Ok(()) };
        if !k.roots.iter().any(|r| path.starts_with(r)) || k.found.contains_key(path) {
            return Ok(());
        }
    }
    // As the request holds it, not a second copy of it.
    let bytes = match read {
        Some(read) => read,
        None => match read_once(path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Ok(()),
        },
    };
    let mut k = KEEPING.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(k) = k.as_mut() {
        k.found.entry(path.to_path_buf()).or_insert(bytes);
    }
    Ok(())
}

/// Notes that `path` isn't what its request read, and says so.
fn found_changed(path: &Path) -> Error {
    expected(path, |e| {
        e.changed.get_or_insert_with(|| path.to_path_buf());
    });
    changed_since(path)
}

fn changed_since(path: &Path) -> Error {
    Error::new(
        Code::Conflict,
        format!("Changed since you read it: {}", path.display()),
    )
    .with("path", path)
}

/// Removes the file at `path` and notes it; a file already gone is no
/// error.
pub fn remove_file(path: &Path) -> Result<()> {
    keep_found(path)?;
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::io(path, &e)),
    }
    note_removed(path);
    Ok(())
}

/// Removes the folder at `dir` with all that is left in it, each file
/// kept first and noted as [`remove_file`] does; one already gone is no
/// error.
pub fn remove_dir_all(dir: &Path) -> Result<()> {
    let mut files = Vec::new();
    let mut walk = vec![dir.to_path_buf()];
    while let Some(d) = walk.pop() {
        let entries = match fs::read_dir(&d) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(&d, &e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(&d, &e))?;
            let kind = entry.file_type().map_err(|e| Error::io(&d, &e))?;
            if kind.is_dir() {
                walk.push(entry.path());
            } else if kind.is_file() && !is_temporary(&entry.file_name().to_string_lossy()) {
                files.push(entry.path());
            }
        }
    }
    for f in &files {
        keep_found(f)?;
    }
    match fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::io(dir, &e)),
    }
    for f in &files {
        note_removed(f);
    }
    note_removed(dir);
    Ok(())
}

/// `path` relative to `root`, with `/` on every platform.
pub fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// On Windows `canonicalize` gives a verbatim path (`\\?\C:\…`). Agents see
/// the ordinary `C:\…` form, which is what `init` reports too. UNC paths and
/// paths too long for the ordinary form stay verbatim.
pub fn plain(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(rest) = p.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
            && rest.as_bytes().get(1) == Some(&b':')
            && rest.len() < 260
        {
            return PathBuf::from(rest);
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// What a tracked request wrote is told from what anybody writes later,
    /// however it wrote it; a file elsewhere, a cache's, isn't read for it.
    #[test]
    fn a_request_knows_what_it_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let (root, cache) = (dir.path().join("p"), dir.path().join("cache"));
        fs::create_dir(&root).unwrap();
        let at = |n: &str| root.join(n);
        fs::write(at("gone"), "old").unwrap();
        keep_found_under(&root);
        let tracking = Tracking::begin(&root);
        let big = "0123456789".repeat(Print::PIECE / 4);
        write_atomic(&at("one"), "first").unwrap();
        write_atomic(&at("one"), "last").unwrap();
        write_atomic_with(&at("streamed"), |f| f.write_all(big.as_bytes())).unwrap();
        write_batch(&[(at("batch"), b"batch")]).unwrap();
        remove_file(&at("gone")).unwrap();
        assert!(keeps_made(&at("one")) && !keeps_made(&cache));
        for n in ["one", "streamed", "batch", "gone"] {
            fs::write(at(n), "somebody else's").unwrap();
        }
        let (made, _) = tracking.end();
        assert!(!keeps_made(&at("one")), "nothing is tracked under it now");
        let found = take_found(&root);
        let wrote = [
            ("one", Some("last")),
            ("streamed", Some(big.as_str())),
            ("batch", Some("batch")),
            ("gone", None),
        ];
        for (n, want) in wrote {
            let want = want.map(|t| Print::of(t.as_bytes()));
            assert_eq!(made[&at(n)], want, "{n}");
        }
        assert_eq!(made.len(), 4);
        assert_eq!(found[&at("gone")].as_deref(), Some(&b"old"[..]));
        let other = big.replacen('9', "8", 1);
        assert_ne!(Print::of(big.as_bytes()), Print::of(other.as_bytes()));
    }

    /// An overlay reads as the files it stands for, copied and changed.
    #[test]
    fn an_overlay_reads_as_its_files_changed() {
        let b = |t: &str| -> Arc<[u8]> { Arc::from(t.as_bytes()) };
        let base: BTreeMap<String, Arc<[u8]>> = [
            ("a.json", "a"),
            ("d/x.json", "x"),
            ("d/y.json", "y"),
            ("e/z.json", "z"),
            ("f/g/h.json", "h"),
        ]
        .into_iter()
        .map(|(p, t)| (p.to_owned(), b(t)))
        .collect();
        let over: BTreeMap<String, Option<Arc<[u8]>>> = [
            ("d/x.json", Some(b("x2"))),
            ("d/w.json", Some(b("w"))),
            ("e/z.json", None),
            ("f/g/h.json", None),
            ("f/i.json", Some(b("i"))),
            ("n/new.json", Some(b("n"))),
        ]
        .into_iter()
        .map(|(p, t)| (p.to_owned(), t))
        .collect();
        let mut want = base.clone();
        for (p, t) in &over {
            match t {
                Some(t) => {
                    want.insert(p.clone(), t.clone());
                }
                None => {
                    want.remove(p);
                }
            }
        }
        let o = Overlay {
            base: &base,
            over: &over,
        };
        for dir in ["", "d", "e", "f", "f/g", "n", "nothing"] {
            assert_eq!(o.list(dir).unwrap(), want.list(dir).unwrap(), "{dir}");
            assert_eq!(o.is_dir(dir).unwrap(), want.is_dir(dir).unwrap(), "{dir}");
        }
        for p in [
            "a.json", "d/x.json", "d/w.json", "e/z.json", "f/i.json", "zz",
        ] {
            assert_eq!(o.read(p).unwrap(), want.read(p).unwrap(), "{p}");
        }
    }

    /// #1279: the temporary file write_atomic writes through is told by
    /// its name, and is the name write_atomic uses.
    #[test]
    fn write_atomics_temporaries_are_named() {
        assert_eq!(temporary_name("0abc.json"), ".0abc.json.tmp");
        assert!(is_temporary(".0abc.json.tmp"));
        assert!(is_temporary(&temporary_name("Spec.pdf")));
        assert!(is_temporary(&temporary_name(".gitattributes")));
        for name in [
            "0abc.json",
            ".gitattributes",
            "notes.tmp",
            ".tmp",
            "..tmp",
            "a.json.tmp",
        ] {
            assert!(!is_temporary(name), "{name}");
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.json");
        // A write that fails mid-way leaves its temporary there to look at.
        let r = write_atomic_with(&path, |f| {
            f.write_all(b"{")?;
            assert!(dir.path().join(temporary_name("f.json")).exists());
            Err::<(), _>(std::io::Error::other("stop"))
        });
        assert!(r.is_err());
        assert!(!dir.path().join(temporary_name("f.json")).exists());
    }

    /// Deferred syncs drain without anyone waiting on them, and every file
    /// reads as written (issue #270). Deferral lasts for the process, so it
    /// runs in a child of its own: the other tests here write synced,
    /// whatever order they run in.
    #[test]
    fn deferred_syncs_drain_on_their_own_thread() {
        let dir = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "source::tests::deferred_child",
                "--ignored",
                "--nocapture",
            ])
            .env("RYU_DOC_DEFERRED", dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        // The child really ran: its files are there.
        assert!(dir.path().join("f49.json").exists());
        assert!(SYNCER.get().is_none(), "deferral leaked into this process");
    }

    /// The body of `deferred_syncs_drain_on_their_own_thread`, run as a
    /// child of it.
    #[test]
    #[ignore = "a child process of deferred_syncs_drain_on_their_own_thread"]
    fn deferred_child() {
        let Some(dir) = std::env::var_os("RYU_DOC_DEFERRED") else {
            return;
        };
        let dir = Path::new(&dir);
        defer_syncs();
        // The sync thread is held back, so a write that waited for its sync
        // would never return: every one has, with no sync done. No clock:
        // on a busy disk plain writes alone take seconds (#2585).
        let held = hold_syncs();
        for i in 0..50 {
            write_atomic(&dir.join(format!("f{i}.json")), format!("{{\"i\": {i}}}")).unwrap();
        }
        assert_eq!((pending_syncs(), sync_stats().files), (50, 0));
        // Let go, the thread syncs all fifty by itself: no `flush_syncs`
        // asks it to. The two minutes only end a hang with a message.
        drop(held);
        let let_go = Instant::now();
        while (pending_syncs(), sync_stats().files) != (0, 50) {
            assert!(
                let_go.elapsed() < Duration::from_secs(120),
                "two minutes after its hold ended the sync thread still has {} of 50 to do: {:?}",
                pending_syncs(),
                sync_stats()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        flush_syncs();
        assert_eq!(pending_syncs(), 0);
        for i in 0..50 {
            let got = fs::read_to_string(dir.join(format!("f{i}.json"))).unwrap();
            assert_eq!(got, format!("{{\"i\": {i}}}"));
        }
        // What the syncer did is counted (#1050): every file synced, in
        // one batch or more, the longest no longer than all of them.
        let s = sync_stats();
        assert!(s.batches >= 1 && s.files >= 50, "{s:?}");
        assert!(
            s.longest_file <= s.longest_batch && s.longest_batch <= s.total,
            "{s:?}"
        );
    }

    /// #1192: a batch held with [`hold_syncs`] queues its syncs without
    /// draining them, so the sync thread's flushes never run beside the
    /// batch's writes (on NTFS they stalled them: a 100,000-file import
    /// took 270 s instead of 90). The hold's end, a panic's included, lets
    /// them drain, and [`flush_syncs`] waits for every one, held or not.
    /// Runs in a child of its own, as `deferred_syncs_drain_on_their_own_thread`.
    #[test]
    fn held_syncs_wait_for_their_batch() {
        let dir = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "source::tests::held_child",
                "--ignored",
                "--nocapture",
            ])
            .env("RYU_DOC_HELD", dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(dir.path().join("h69.json").exists());
        assert!(SYNCER.get().is_none(), "deferral leaked into this process");
    }

    /// The body of `held_syncs_wait_for_their_batch`, run as a child of it.
    #[test]
    #[ignore = "a child process of held_syncs_wait_for_their_batch"]
    fn held_child() {
        let Some(dir) = std::env::var_os("RYU_DOC_HELD") else {
            return;
        };
        let dir = Path::new(&dir);
        let write = |i: usize| {
            write_atomic(&dir.join(format!("h{i}.json")), format!("{{\"i\": {i}}}")).unwrap();
        };
        defer_syncs();
        {
            let _batch = hold_syncs();
            (0..50).for_each(write);
            // Time enough for the sync thread to drain, were it let.
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(pending_syncs(), 50, "drained while held");
            // #1270: one folder's syncs counted apart from the rest.
            assert_eq!(pending_syncs_under(dir), 50);
            assert_eq!(pending_syncs_under(&dir.join("elsewhere")), 0);
        }
        flush_syncs();
        assert_eq!(pending_syncs(), 0);
        assert_eq!(pending_syncs_under(dir), 0);
        // A batch that panics ends its hold all the same.
        let r = std::panic::catch_unwind(|| {
            let _batch = hold_syncs();
            (50..60).for_each(write);
            panic!("a batch fails mid-way");
        });
        assert!(r.is_err());
        flush_syncs();
        assert_eq!(pending_syncs(), 0);
        // flush_syncs inside a hold drains it rather than waiting forever.
        let batch = hold_syncs();
        (60..70).for_each(write);
        flush_syncs();
        assert_eq!(pending_syncs(), 0);
        drop(batch);
        for i in 0..70 {
            let got = fs::read_to_string(dir.join(format!("h{i}.json"))).unwrap();
            assert_eq!(got, format!("{{\"i\": {i}}}"));
        }
    }

    /// The writer of `kill_never_tears_a_file`, run as a child of it: it
    /// writes two 64 KiB contents in turn, deferring syncs, until killed.
    #[test]
    #[ignore = "a child process of kill_never_tears_a_file"]
    fn writer_child() {
        let Some(path) = std::env::var_os("RYU_DOC_WRITER") else {
            return;
        };
        defer_syncs();
        let (a, b) = (vec![b'a'; 65536], vec![b'b'; 65536]);
        for c in [&a, &b].into_iter().cycle() {
            write_atomic(Path::new(&path), c).unwrap();
        }
    }

    /// A writer killed at any moment leaves the old file or the new one,
    /// never a torn one. (A power cut can't be made in a test: then a
    /// rename-over still leaves one or the other on ext4, APFS and NTFS,
    /// and only writes not yet synced can be lost.)
    #[test]
    fn kill_never_tears_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        write_atomic(&path, vec![b'a'; 65536]).unwrap();
        for round in 0..30u64 {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "source::tests::writer_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("RYU_DOC_WRITER", &path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            std::thread::sleep(Duration::from_millis(20 + round * 7 % 60));
            child.kill().unwrap();
            child.wait().unwrap();
            let got = fs::read(&path).unwrap();
            assert!(
                got == vec![b'a'; 65536] || got == vec![b'b'; 65536],
                "round {round}: torn, {} bytes",
                got.len()
            );
        }
    }

    #[test]
    fn files_behind_an_arc_read_as_themselves() {
        let files: BTreeMap<String, Arc<[u8]>> =
            BTreeMap::from([("parts/a/part.json".into(), Arc::from(&b"{}"[..]))]);
        let shared = Arc::new(files);
        assert_eq!(shared.list("parts").unwrap(), [("a".to_owned(), Kind::Dir)]);
        assert_eq!(
            shared.read("parts/a/part.json").unwrap(),
            Some(b"{}".to_vec())
        );
        let bytes = shared.read_shared("parts/a/part.json").unwrap().unwrap();
        assert!(Arc::ptr_eq(&bytes, &shared["parts/a/part.json"]));
    }

    #[test]
    fn streamed_writes_land_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.bin");
        let n = write_atomic_with(&path, |f| {
            for k in 0..4u8 {
                f.write_all(&[k; 3])?;
            }
            Ok(12)
        })
        .unwrap();
        assert_eq!(n, 12);
        assert_eq!(
            fs::read(&path).unwrap(),
            [0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3]
        );
        // A write that fails part way leaves the old file and no temporary.
        let e = write_atomic_with(&path, |f| {
            f.write_all(b"half")?;
            Err::<(), _>(std::io::Error::other("stopped"))
        })
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::Io);
        assert_eq!(fs::read(&path).unwrap().len(), 12);
        assert!(!dir.path().join(".out.bin.tmp").exists());
    }

    #[test]
    fn files_in_memory_list_as_folders() {
        let files: BTreeMap<String, Vec<u8>> = [
            ("ryucad.json", "m"),
            ("parts/a/part.json", "a"),
            ("parts/a/features/x.json", "x"),
            ("parts/b/part.json", "b"),
            ("partsy", "not under parts"),
        ]
        .into_iter()
        .map(|(p, b)| (p.to_owned(), b.as_bytes().to_vec()))
        .collect();
        let names = |dir: &str| -> Vec<(String, Kind)> { files.list(dir).unwrap() };
        assert_eq!(
            names(""),
            [
                ("parts".to_owned(), Kind::Dir),
                ("partsy".to_owned(), Kind::File),
                ("ryucad.json".to_owned(), Kind::File)
            ]
        );
        assert_eq!(
            names("parts"),
            [("a".to_owned(), Kind::Dir), ("b".to_owned(), Kind::Dir)]
        );
        assert_eq!(
            names("parts/a"),
            [
                ("features".to_owned(), Kind::Dir),
                ("part.json".to_owned(), Kind::File)
            ]
        );
        assert!(names("parts/c").is_empty());
        assert_eq!(
            files.read("parts/b/part.json").unwrap(),
            Some(b"b".to_vec())
        );
        assert_eq!(files.read("parts/b").unwrap(), None);
    }

    #[test]
    fn the_folder_lists_and_reads() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("parts/a")).unwrap();
        fs::write(dir.path().join("parts/a/part.json"), "a").unwrap();
        let f = Folder(dir.path());
        assert_eq!(f.list("").unwrap(), [("parts".to_owned(), Kind::Dir)]);
        assert_eq!(
            f.list("parts/a").unwrap(),
            [("part.json".to_owned(), Kind::File)]
        );
        assert!(f.list("nowhere").unwrap().is_empty());
        assert_eq!(f.read("parts/a/part.json").unwrap(), Some(b"a".to_vec()));
        assert_eq!(f.read("parts/a/none.json").unwrap(), None);
        assert_eq!(f.read("parts/a").unwrap(), None);
    }

    fn every_file(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                every_file(&p, out);
            } else {
                out.push(p);
            }
        }
    }

    /// A batch writes every file, leaves no temporary, and waits on the
    /// disk twice, not once a file (#847).
    #[test]
    fn a_batch_writes_every_file_and_leaves_no_temporary() {
        let dir = tempfile::tempdir().unwrap();
        let contents: Vec<(PathBuf, Vec<u8>)> = (0..300)
            .map(|k| {
                (
                    dir.path().join(format!("parts/p{}/f{k}.json", k % 7)),
                    format!("{{\"k\": {k}}}").into_bytes(),
                )
            })
            .collect();
        let files: Vec<(PathBuf, &[u8])> = contents
            .iter()
            .map(|(p, b)| (p.clone(), b.as_slice()))
            .collect();
        let done = write_batch(&files).unwrap();
        assert_eq!(done.files, 300);
        #[cfg(target_os = "linux")]
        assert_eq!(done.barriers, 2, "one syncfs before the renames, one after");
        for (p, b) in &contents {
            assert_eq!(&fs::read(p).unwrap(), b);
        }
        let mut all = Vec::new();
        every_file(dir.path(), &mut all);
        assert_eq!(all.len(), 300);
        assert!(
            all.iter()
                .all(|p| !is_temporary(&p.file_name().unwrap().to_string_lossy()))
        );
    }

    /// A write that fails before the renames renames nothing and leaves no
    /// temporary: every file is as it was.
    #[test]
    fn a_batch_that_fails_renames_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("blocker"), "a file, not a folder").unwrap();
        fs::write(dir.path().join("kept.json"), "old").unwrap();
        let files: Vec<(PathBuf, &[u8])> = vec![
            (dir.path().join("kept.json"), b"new".as_slice()),
            (dir.path().join("blocker/inside.json"), b"x".as_slice()),
        ];
        assert!(write_batch(&files).is_err());
        assert_eq!(
            fs::read_to_string(dir.path().join("kept.json")).unwrap(),
            "old"
        );
        let mut all = Vec::new();
        every_file(dir.path(), &mut all);
        assert_eq!(all.len(), 2, "{all:?}");
    }
}
