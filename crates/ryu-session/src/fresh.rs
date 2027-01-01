//! Keeping a session fresh against the files. The files are the truth:
//! before every request a session checks each file it depends on. An
//! unchanged size and modification time is trusted unless the time is too
//! recent to be reliable; otherwise the content is read again. The stamps
//! keep every file's bytes, so a snapshot of the project costs no reading.
//! Which files a session depends on is the product's to say.
//!
//! A daemon narrows the check with file events ([`Watch`]): the paths
//! events named since the last request are checked, and the rest are
//! trusted. Events only name paths; what changed is still read from the
//! files.

use ryu_doc::error::{Error, Result};
use ryu_doc::source::relative;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[cfg(test)]
mod race;
mod watched;
pub use watched::{
    EVENTS_IN_ORDER, Fresh, Tracked, before_request, disagreements, next_check_writes,
    no_watch_var, walk_at,
};

/// A modification time this close to when it was read may be followed by
/// another write in the same timestamp tick, so it isn't trusted: the
/// window for a time in whole seconds (FAT and exFAT give 2 s, HFS+ and
/// some network shares 1 s).
const RACY: Duration = Duration::from_secs(2);

/// [`RACY`] for a time with a sub-second part (NTFS gives 100 ns, ext4,
/// APFS and most others ns): such a file system stamps with the clock's
/// tick (about 15.6 ms on Windows, 1 to 10 ms on Linux), so this covers
/// a tick with room for a little clock skew (#1050).
const RACY_FINE: Duration = Duration::from_millis(100);

/// How long after its modification time a file's stamp can be trusted.
/// A write after the read that took the stamp gets a time at least a
/// tick later, so once the read came a tick after the time, an unchanged
/// time and length prove the bytes unchanged (racy-git's argument). The
/// tick is judged from the time itself: one with no sub-second part may
/// be a coarse file system's, and keeps the 2 s window (#1050).
fn racy_window(modified: SystemTime) -> Duration {
    match modified.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) if d.subsec_nanos() != 0 => RACY_FINE,
        _ => RACY,
    }
}

/// A file's content, shared: snapshots, dry runs and the activity log hold
/// the very bytes the stamps do.
pub type Bytes = Arc<[u8]>;

/// A project's files and their contents, by relative path with `/`.
pub type Files = BTreeMap<String, Bytes>;

#[derive(Clone, Debug, PartialEq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    bytes: Arc<[u8]>,
}

/// Every file a session depends on, as last read.
#[derive(Clone, Debug)]
pub struct Stamps {
    stamps: BTreeMap<PathBuf, Stamp>,
    /// The same files by relative path, kept as the stamps change, so a
    /// snapshot is a pointer: at 100,000 files, building one took about
    /// 27 ms, and every write took two or three. Changing it while a
    /// snapshot is held copies it once (copy on write).
    files: Arc<Files>,
    stamped_at: SystemTime,
    /// How many files the last scan read (#1050).
    reads: usize,
    /// How much longer scans may wait for files that are gone to be back
    /// (#2779): [`BACK`] as a session opens and as it is checked before a
    /// request, otherwise nothing.
    left: Duration,
}

/// What lists the tracked files at or under a path relative to the root.
type ListAt<'a> = &'a (dyn Fn(&str) -> Result<Vec<(PathBuf, fs::Metadata)>> + Sync);

impl Default for Stamps {
    fn default() -> Self {
        Stamps {
            stamps: BTreeMap::new(),
            files: Arc::default(),
            stamped_at: SystemTime::now(),
            reads: 0,
            left: Duration::ZERO,
        }
    }
}

impl Stamps {
    /// The stamps of files that never change on disk (a Git revision's,
    /// under `root`): a scan would read every one again.
    pub fn frozen(root: &Path, files: Files) -> Stamps {
        let stamps = files
            .iter()
            .map(|(rel, bytes)| {
                let bytes = Arc::clone(bytes);
                let path = rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
                let stamp = Stamp {
                    modified: None,
                    len: bytes.len() as u64,
                    bytes,
                };
                (path, stamp)
            })
            .collect();
        Stamps {
            stamps,
            files: Arc::new(files),
            stamped_at: SystemTime::now(),
            reads: 0,
            left: Duration::ZERO,
        }
    }

    /// The file at `rel` under `root` holds `bytes`, as [`Stamps::frozen`]
    /// stamps one, without the others being stamped again.
    fn lay(&mut self, root: &Path, rel: &str, bytes: Bytes) {
        let path = rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
        let stamp = Stamp {
            modified: None,
            len: bytes.len() as u64,
            bytes: Arc::clone(&bytes),
        };
        self.stamps.insert(path, stamp);
        Arc::make_mut(&mut self.files).insert(rel.to_owned(), bytes);
    }

    /// Checks every file in `files` (each with its metadata, as
    /// [`read_dir`] gives them) against its stamp, reading only those whose
    /// size or time moved or whose time is too recent to trust. Returns
    /// what changed, relative to `root`, sorted: `created`, `modified` or
    /// `deleted`. A file gone since it was listed (#2779) is as one never
    /// listed (an editor's temporary one, renamed over the file it saves).
    /// A scan that fails changes no stamp, so the next finds what it found
    /// (#2366).
    pub fn scan(
        &mut self,
        root: &Path,
        files: Vec<(PathBuf, fs::Metadata)>,
    ) -> Result<Vec<(String, &'static str)>> {
        self.scan_under(root, files, &[root.to_path_buf()])
    }

    /// [`Stamps::scan`] of the files at or under the paths in `under`
    /// (those `files` lists, from the folders and files events named):
    /// a stamp under one of them that `files` doesn't list is deleted,
    /// and stamps elsewhere are left as they are.
    pub fn scan_under(
        &mut self,
        root: &Path,
        files: Vec<(PathBuf, fs::Metadata)>,
        under: &[PathBuf],
    ) -> Result<Vec<(String, &'static str)>> {
        self.scan_waiting(root, files, under, &|rel| {
            let path = rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
            let file = fs::metadata(&path).ok().filter(fs::Metadata::is_file);
            Ok(file.map(|m| (path, m)).into_iter().collect())
        })
    }

    /// [`Stamps::scan_under`], waiting for files the stamps hold that are
    /// gone, for as long as is left ([`come_back`]): some tools save a
    /// file by deleting it and writing it again. The first scan holds
    /// none, so it waits for those it was given and couldn't read.
    /// `listed_at` says which are tracked again.
    fn scan_waiting(
        &mut self,
        root: &Path,
        files: Vec<(PathBuf, fs::Metadata)>,
        under: &[PathBuf],
        listed_at: ListAt,
    ) -> Result<Vec<(String, &'static str)>> {
        use rayon::prelude::*;
        let mut changes = Vec::new();
        // Hashed: ordering paths compares them a component at a time.
        let mut listed = std::collections::HashSet::with_capacity(files.len());
        let mut untrusted = Vec::new();
        for (path, meta) in files {
            // A write's temporary is renamed away or removed as its write
            // ends: never a file of the project's (#1279).
            if path
                .file_name()
                .is_some_and(|n| ryu_doc::source::is_temporary(&n.to_string_lossy()))
            {
                continue;
            }
            if !listed.insert(path.clone()) {
                continue;
            }
            let (modified, len) = (meta.modified().ok(), meta.len());
            let old = self.stamps.get(&path);
            // Trusted only when the last scan came a whole window after
            // the time: a time later than the scan's own clock (skew, or
            // a stamp in the future) is never trusted.
            let trusted = match (old, modified) {
                (Some(o), Some(m)) => {
                    o.modified == Some(m)
                        && o.len == len
                        && self
                            .stamped_at
                            .checked_sub(racy_window(m))
                            .is_some_and(|t| m < t)
                }
                _ => false,
            };
            if !trusted {
                untrusted.push((path, modified, len));
            }
        }
        self.reads = untrusted.len();
        // Read side by side (#238: a new session reads every file, 107,500
        // at design 192's benchmark), the first failure in order winning.
        let read: Vec<_> = untrusted
            .into_par_iter()
            .map(|(path, modified, len)| {
                let bytes = match fs::read(&path) {
                    Ok(bytes) => Some(bytes),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(Error::io(&path, &e)),
                };
                Ok((path, modified, len, bytes))
            })
            .collect();
        // Every one read, or no stamp changes.
        let read = read.into_iter().collect::<Result<Vec<_>>>()?;
        let first = self.stamps.is_empty() && self.files.is_empty();
        let mut there = Vec::with_capacity(read.len());
        let mut gone = Vec::new();
        for (path, modified, len, bytes) in read {
            match bytes {
                Some(bytes) => there.push((path, modified, len, bytes)),
                None => {
                    listed.remove(&path);
                    if first {
                        gone.push(path);
                    }
                }
            }
        }
        for u in under {
            gone.extend(
                self.stamps
                    .range(u.clone()..)
                    .map(|(p, _)| p)
                    .take_while(|p| p.starts_with(u))
                    .filter(|p| !listed.contains(*p))
                    .cloned(),
            );
        }
        gone.sort();
        gone.dedup();
        let gone = come_back(root, gone, &mut there, listed_at, &mut self.left)?;
        let read = there;
        if first {
            // The first scan: every file is new, and the maps are built
            // whole rather than a file at a time.
            let mut created = Vec::with_capacity(read.len());
            let mut files = Vec::with_capacity(read.len());
            let mut stamps = Vec::with_capacity(read.len());
            for (path, modified, len, bytes) in read {
                let bytes: Arc<[u8]> = bytes.into();
                let rel = relative(root, &path);
                files.push((rel.clone(), Arc::clone(&bytes)));
                created.push((rel, "created"));
                stamps.push((
                    path,
                    Stamp {
                        modified,
                        len,
                        bytes,
                    },
                ));
            }
            self.files = Arc::new(files.into_iter().collect());
            self.stamps = stamps.into_iter().collect();
            self.stamped_at = SystemTime::now();
            created.sort();
            return Ok(created);
        }
        for (path, modified, len, bytes) in read {
            let bytes: Arc<[u8]> = bytes.into();
            let old = self.stamps.get(&path);
            let change = match old {
                None => Some("created"),
                Some(o) if o.bytes != bytes => Some("modified"),
                Some(_) => None,
            };
            // Read again but unchanged (a stamp too new to trust): the
            // files already hold these bytes, so the map is left alone (a
            // snapshot someone holds would be copied whole) and only the
            // stamp moves on, keeping the bytes it had (#1158).
            let bytes = match (change, old) {
                (None, Some(o)) => Arc::clone(&o.bytes),
                _ => bytes,
            };
            if let Some(c) = change {
                changes.push((path.clone(), c));
                Arc::make_mut(&mut self.files).insert(relative(root, &path), Arc::clone(&bytes));
            }
            self.stamps.insert(
                path,
                Stamp {
                    modified,
                    len,
                    bytes,
                },
            );
        }
        for path in gone {
            if self.stamps.remove(&path).is_some() {
                Arc::make_mut(&mut self.files).remove(&relative(root, &path));
                changes.push((path, "deleted"));
            }
        }
        self.stamped_at = SystemTime::now();
        let mut changes: Vec<(String, &'static str)> = changes
            .into_iter()
            .map(|(p, c)| (relative(root, &p), c))
            .collect();
        changes.sort();
        Ok(changes)
    }

    /// How many files the last scan read: those whose stamp moved or
    /// was too recent to trust (#1050).
    pub fn last_reads(&self) -> usize {
        self.reads
    }

    /// Every file as last read, relative to the root the stamps were
    /// taken under: shared, so taking one costs nothing.
    pub fn snapshot(&self) -> Arc<Files> {
        Arc::clone(&self.files)
    }

    /// A hash of every file as last read.
    pub fn digest(&self) -> String {
        let mut h = blake3::Hasher::new();
        for (path, s) in &self.stamps {
            let p = path.to_string_lossy();
            h.update(&(p.len() as u64).to_le_bytes());
            h.update(p.as_bytes());
            h.update(&(s.bytes.len() as u64).to_le_bytes());
            h.update(&s.bytes);
        }
        h.finalize().to_hex().to_string()
    }

    /// The bytes of the file at `path`, as last read.
    pub fn bytes(&self, path: &Path) -> Option<&[u8]> {
        self.stamps.get(path).map(|s| &*s.bytes)
    }

    /// [`Stamps::bytes`], shared.
    pub fn shared(&self, path: &Path) -> Option<Bytes> {
        self.stamps.get(path).map(|s| Arc::clone(&s.bytes))
    }

    /// The paths of the files at or after `from`, in order: those under a
    /// folder come first among them.
    pub fn paths_from(&self, from: &Path) -> impl Iterator<Item = &PathBuf> {
        self.stamps.range(from.to_path_buf()..).map(|(p, _)| p)
    }
}

/// What file events say changed since the last [`Watch::changes`].
#[derive(Clone, Debug, PartialEq)]
pub enum Changes {
    /// These paths (relative to the project, with `/`, files or folders)
    /// and nothing else.
    Paths(BTreeSet<String>),
    /// Anything may have: check every file. Why: the watch just started,
    /// events overflowed or failed, the project folder itself moved, or
    /// events came too late.
    All(&'static str),
}

/// How long [`Watch::changes`] waits for its own marker's event before it
/// gives up and asks for a full check.
const MARKER_WAIT: Duration = Duration::from_secs(2);

/// One marker file, as a [`Marker`]'s round makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Make {
    /// A new file, `<n>`.
    Create,
    /// An empty `t`, renamed to `<n>`.
    Rename,
}

/// How [`Watch::changes`] makes its marker. FSEvents numbers an event that
/// comes of a rename, or of a write to a file renamed a moment before,
/// after a marker made by creating a file, though the write came first;
/// a marker made by a rename queues behind those but not behind in-place
/// writes (ryucad 40). Each kind orders only behind events of its own, so
/// a marker made both ways in turn waits for both (ryucad 47, #1389).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    /// A new file, `<n>`.
    Create,
    /// An empty `t`, renamed to `<n>`.
    Rename,
    /// A new file `<n>`, waited for, then an empty `t` renamed to `<n+1>`
    /// and waited for.
    Both,
}

/// Sets every watch's [`Marker`] in a process: `create`, `rename` or
/// `both`. The race and `scripts/watch-field.sh` compare them.
pub const MARKER_VAR: &str = "RYU_SESSION_WATCH_MARKER";

impl Marker {
    /// The platform's marker: made twice on macOS (ryucad 47), created
    /// elsewhere.
    pub const DEFAULT: Marker = if cfg!(target_os = "macos") {
        Marker::Both
    } else {
        Marker::Create
    };

    /// The marker [`Marker::name`] names.
    pub fn parse(name: &str) -> Option<Marker> {
        [Marker::Create, Marker::Rename, Marker::Both]
            .into_iter()
            .find(|m| m.name() == name)
    }

    /// [`MARKER_VAR`]'s marker, or [`Marker::DEFAULT`].
    fn from_env() -> Marker {
        std::env::var(MARKER_VAR)
            .ok()
            .and_then(|v| Marker::parse(&v))
            .unwrap_or(Marker::DEFAULT)
    }

    /// Its name, as [`MARKER_VAR`] takes it.
    pub fn name(self) -> &'static str {
        match self {
            Marker::Create => "create",
            Marker::Rename => "rename",
            Marker::Both => "both",
        }
    }

    /// The markers one [`Watch::changes`] makes and waits for, in turn.
    /// Where every path shares one event queue (inotify, FSEvents) one
    /// marker is a round; on Windows each folder has its own queue, so a
    /// second round catches what the first released.
    fn rounds(self) -> Vec<Make> {
        let once = if cfg!(windows) { 2 } else { 1 };
        match self {
            Marker::Create => vec![Make::Create; once],
            Marker::Rename => vec![Make::Rename; once],
            Marker::Both => vec![Make::Create, Make::Rename],
        }
    }
}

/// Names a file every watch in the process appends its events and
/// barriers to, a line each: what a miss in the field was (ryucad 40).
/// An absolute path: a daemon runs from its project's folder.
pub const TRACE_VAR: &str = "RYU_SESSION_WATCH_TRACE";

/// A watch's trace ([`TRACE_VAR`], [`Watch::trace_to`]), off until it is
/// given a file. Lines are buffered and written out at each barrier, so a
/// traced event costs no write of its own, and an untraced one one atomic
/// load.
struct Trace {
    on: AtomicBool,
    out: Mutex<Option<std::io::BufWriter<fs::File>>>,
    since: Instant,
    /// This watch's number in the process: watches sharing a file tell
    /// their lines apart by it.
    watch: u64,
}

/// Watches started in this process, for [`Trace::watch`].
static WATCHES: AtomicU64 = AtomicU64::new(0);

impl Trace {
    fn new() -> Trace {
        Trace {
            on: AtomicBool::new(false),
            out: Mutex::new(None),
            since: Instant::now(),
            watch: WATCHES.fetch_add(1, Ordering::Relaxed) + 1,
        }
    }

    fn on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// Appends to `path` from now on, starting with a line naming `root`
    /// and the marker's kind. A file that can't be opened is said once on
    /// stderr, and nothing is traced.
    fn to(&self, path: &Path, root: &Path, marker: Marker) {
        match fs::OpenOptions::new().create(true).append(true).open(path) {
            Ok(f) => {
                *self.out.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(std::io::BufWriter::new(f));
                self.on.store(true, Ordering::Relaxed);
                self.line(
                    format_args!("start root={} marker={}", root.display(), marker.name()),
                    true,
                );
            }
            Err(e) => eprintln!(
                "ryu-session: can't trace to {} ({e}); not tracing",
                path.display()
            ),
        }
    }

    /// One line, `w<watch> <µs since it started> <what>`, written out now
    /// when `flush`.
    fn line(&self, what: std::fmt::Arguments, flush: bool) {
        if !self.on() {
            return;
        }
        let mut out = self.out.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(o) = out.as_mut() {
            let _ = writeln!(
                o,
                "w{} {} {what}",
                self.watch,
                self.since.elapsed().as_micros()
            );
            if flush {
                let _ = o.flush();
            }
        }
    }
}

/// File events for a project folder (inotify, FSEvents and
/// ReadDirectoryChangesW, each directly), so a request checks
/// only the paths they name. Events come on a thread of their own and may
/// lag the writes they report, so before a request takes them the watch
/// marks the moment it started: it makes a file in a folder of its own,
/// watched by the same watcher, and waits for that file's event. Events
/// arrive in order, so by then every change made before the request has
/// been reported.
pub struct Watch {
    markers: PathBuf,
    /// The project folder as given and canonical, for this process's own
    /// writes ([`ryu_doc::source::take_written`]).
    roots: [PathBuf; 2],
    seen: Arc<(Mutex<Seen>, Condvar)>,
    next: u64,
    /// Whether [`Watch::changes`] flushes FSEvents after its marker: off
    /// until ryucad 39.B proves it (#1389).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    flush: bool,
    /// How [`Watch::changes`] makes its marker.
    marker: Marker,
    /// The markers the last barrier heard, each with its event's ID (0
    /// where events carry none): the trace's evidence of which queue a
    /// late event slipped past (ryucad 47).
    heard: Vec<(u64, u64)>,
    /// Where its events and barriers are traced, if anywhere.
    trace: Arc<Trace>,
    // Dropped last: it stops the event thread.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    watcher: Watcher,
}

/// Where an event came from, as far as its backend says: FSEvents' event
/// ID and flags (macOS). The other backends give none (`id` and `flags`
/// 0). Whether this process caused it isn't asked: the stream takes
/// notify's flags alone, without `MarkSelf`, which bought only that
/// (ryucad 39.B). The flags are for the trace (ryucad 40).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Origin {
    id: u64,
    flags: u32,
}

#[derive(Debug, Default)]
struct Seen {
    paths: BTreeSet<String>,
    all: Option<&'static str>,
    marker: u64,
    /// The highest marker [`Watch::changes`] has made: no event names a
    /// marker above it, whatever is in the folder (#1435).
    made: u64,
    /// The newest marker's event ID (0 where events carry none).
    marker_id: u64,
    /// The marker ID of the last barrier [`Watch::changes`] passed: a
    /// project event at or below it, heard after it, came late (#1389).
    barrier_id: u64,
    /// Such events, counted for `daemon status`.
    late: u64,
    /// The lowest event ID each project path has had since the race test
    /// last cleared it: its evidence of which side of a missed write's own
    /// barrier the write's events fell (#1389; cleared before each outside
    /// write, so no older event is taken for it, #1436's review).
    #[cfg(test)]
    ids: std::collections::BTreeMap<String, u64>,
}

impl Watch {
    /// Watches `root` and everything under it, keeping the events whose
    /// paths (relative, with `/`) `keep` accepts, with its markers in a
    /// folder of its own in `markers` (a private folder outside the
    /// project, made if needed and emptied). An error says why the folder
    /// can't be watched (a filesystem without events, a watch limit
    /// reached).
    ///
    /// The folder is this watch's alone (#1435): a daemon started again on
    /// the same project empties the last one's markers, and FSEvents can
    /// hand the new watch that removal as an event on the old daemon's
    /// last marker. Named by number in a shared folder, it passed every
    /// barrier up to its number at once.
    pub fn start(
        root: &Path,
        markers: &Path,
        keep: fn(&str) -> bool,
    ) -> std::result::Result<Watch, String> {
        let _ = fs::remove_dir_all(markers);
        let markers = &markers.join(own_folder());
        fs::create_dir_all(markers).map_err(|e| format!("{}: {e}", markers.display()))?;
        let roots = [
            root.to_path_buf(),
            root.canonicalize().map_err(|e| e.to_string())?,
        ];
        let marks = [
            markers.to_path_buf(),
            markers.canonicalize().map_err(|e| e.to_string())?,
        ];
        let seen = Arc::new((
            Mutex::new(Seen {
                all: Some("the watch started"),
                ..Seen::default()
            }),
            Condvar::new(),
        ));
        let into = Arc::clone(&seen);
        let (watched, marked) = (roots[1].clone(), marks[1].clone());
        let own = roots.clone();
        ryu_doc::source::note_writes();
        // One handler for both backends: what an event says, noted under
        // the lock, and anyone waiting on a marker woken.
        let trace = Arc::new(Trace::new());
        let traced = Arc::clone(&trace);
        let on = move |raw: Raw, from: Origin| {
            match &raw {
                Raw::Failed => traced.line(format_args!("failed"), false),
                Raw::Overflow => traced.line(format_args!("overflow"), false),
                Raw::Path(p) => traced.line(
                    format_args!(
                        "event id={} flags={:#x} {}",
                        from.id,
                        from.flags,
                        p.display()
                    ),
                    false,
                ),
            }
            let (lock, ready) = &*into;
            let mut s = lock.lock().unwrap_or_else(|p| p.into_inner());
            match raw {
                Raw::Failed => full(&mut s, "file events failed"),
                Raw::Overflow => full(&mut s, "file events overflowed"),
                Raw::Path(p) => note(&mut s, p, from, &roots, &marks, keep),
            }
            ready.notify_all();
        };
        let watcher = watch_folders(&watched, &marked, on)?;
        let marker = Marker::from_env();
        if let Some(path) = std::env::var_os(TRACE_VAR) {
            trace.to(Path::new(&path), &own[1], marker);
        }
        Ok(Watch {
            markers: marked,
            roots: own,
            seen,
            next: 0,
            flush: false,
            marker,
            heard: Vec::new(),
            trace,
            watcher,
        })
    }

    /// What changed since the last call: once every event of a change
    /// made before this call has come in. Traced, when the watch is.
    pub fn changes(&mut self) -> Changes {
        let started = Instant::now();
        let got = self.barrier();
        if self.trace.on() {
            let (n, id) = self.heard_names();
            let us = started.elapsed().as_micros();
            match &got {
                Changes::All(why) => self.trace.line(
                    format_args!("barrier marker={n} id={id} us={us} full={why}"),
                    true,
                ),
                Changes::Paths(p) => self.trace.line(
                    format_args!("barrier marker={n} id={id} us={us} paths={p:?}"),
                    true,
                ),
            }
        }
        got
    }

    /// The last barrier's markers and their IDs, each comma-separated
    /// (`3,4` and `81,92`), for the trace; the marker it was making, and
    /// the newest marker ID heard, if it heard none.
    fn heard_names(&self) -> (String, String) {
        if self.heard.is_empty() {
            let id = self
                .seen
                .0
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .marker_id;
            return (self.next.to_string(), id.to_string());
        }
        let join = |f: fn(&(u64, u64)) -> u64| {
            self.heard
                .iter()
                .map(|h| f(h).to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        (join(|h| h.0), join(|h| h.1))
    }

    /// Traces this watch's events and barriers to `path` from now on
    /// (appended), as [`TRACE_VAR`] does for a daemon's (ryucad 40).
    pub fn trace_to(&self, path: &Path) {
        self.trace.to(path, &self.roots[1], self.marker);
    }

    /// [`Watch::changes`]'s work: the marker, its wait, the flush, the paths.
    fn barrier(&mut self) -> Changes {
        self.heard.clear();
        let seen = Arc::clone(&self.seen);
        let (lock, ready) = &*seen;
        for make in self.marker.rounds() {
            self.next += 1;
            let n = self.next;
            lock.lock().unwrap_or_else(|p| p.into_inner()).made = n;
            if self.mark(n, make).is_err() {
                return self.take(Some("its marker couldn't be written"));
            }
            let _ = fs::remove_file(self.markers.join((n - 1).to_string()));
            let s = lock.lock().unwrap_or_else(|p| p.into_inner());
            let (s, wait) = ready
                .wait_timeout_while(s, MARKER_WAIT, |s| s.marker < n)
                .unwrap_or_else(|p| p.into_inner());
            if wait.timed_out() {
                drop(s);
                return self.take(Some("file events came too late"));
            }
            self.heard.push((n, s.marker_id));
        }
        // The marker came, so fseventsd has read the kernel's queue past
        // it; a flush hands over whatever it still holds for the stream
        // (#1389). `seen`'s lock is free: the callback may run here.
        #[cfg(target_os = "macos")]
        if self.flush {
            self.watcher.flush();
        }
        self.take(None)
    }

    /// Whether [`Watch::changes`] flushes FSEvents after its marker
    /// (#1389): the race test's switch, and 39.B's barrier once proved.
    /// Elsewhere it changes nothing.
    pub fn flush(&mut self, on: bool) {
        self.flush = on;
    }

    /// How [`Watch::changes`] makes its marker (ryucad 40): the race's and
    /// the tests' switch. A daemon's comes from [`MARKER_VAR`].
    pub fn marker(&mut self, kind: Marker) {
        self.marker = kind;
    }

    /// Makes marker `n` as `make` says.
    fn mark(&self, n: u64, make: Make) -> std::io::Result<()> {
        let at = self.markers.join(n.to_string());
        match make {
            Make::Create => fs::write(at, b""),
            Make::Rename => {
                let t = self.markers.join("t");
                fs::write(&t, b"")?;
                fs::rename(&t, at)
            }
        }
    }

    fn take(&mut self, all: Option<&'static str>) -> Changes {
        let mut s = self.seen.0.lock().unwrap_or_else(|p| p.into_inner());
        // A barrier passed: what comes later at or below its marker's ID
        // came late.
        if all.is_none() {
            s.barrier_id = s.marker_id;
        }
        let mut paths = std::mem::take(&mut s.paths);
        // This process's own writes, whatever events said of them: FSEvents
        // can hand the marker's event over before a file's (issue #263).
        for w in ryu_doc::source::take_written(&self.roots) {
            if let Some(rel) = self.roots.iter().find_map(|r| w.strip_prefix(r).ok()) {
                let rel: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                if !rel.is_empty() {
                    paths.insert(rel.join("/"));
                }
            }
        }
        match all.or(s.all.take()) {
            Some(why) => Changes::All(why),
            None => Changes::Paths(paths),
        }
    }

    /// Project events heard after the barrier they should have come
    /// before (#1389). Only events with IDs (macOS) can be counted.
    pub fn late(&self) -> u64 {
        self.seen.0.lock().unwrap_or_else(|p| p.into_inner()).late
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::{Raw, Watcher};

/// What an event says, whichever backend heard it.
#[cfg(not(target_os = "linux"))]
enum Raw<'a> {
    Overflow,
    Failed,
    Path(&'a Path),
}

/// Watches the project folder recursively and the markers' folder alone,
/// through inotify without `IN_OPEN` (#755: see `linux`).
#[cfg(target_os = "linux")]
fn watch_folders(
    project: &Path,
    markers: &Path,
    mut on: impl FnMut(Raw, Origin) + Send + 'static,
) -> std::result::Result<Watcher, String> {
    Watcher::start(
        &[
            (project.to_path_buf(), true),
            (markers.to_path_buf(), false),
        ],
        move |raw| on(raw, Origin::default()),
    )
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Watcher;

/// Watches the project folder and the markers' folder with one FSEvents
/// stream, each event with its ID (`macos`, #1389).
#[cfg(target_os = "macos")]
fn watch_folders(
    project: &Path,
    markers: &Path,
    on: impl FnMut(Raw, Origin) + Send + 'static,
) -> std::result::Result<Watcher, String> {
    Watcher::start(&[project, markers], on)
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Watcher;

/// Watches the project folder recursively and the markers' folder alone,
/// through ReadDirectoryChangesW (`windows`, #2264).
#[cfg(windows)]
fn watch_folders(
    project: &Path,
    markers: &Path,
    on: impl FnMut(Raw, Origin) + Send + 'static,
) -> std::result::Result<Watcher, String> {
    Watcher::start(&[(project, true), (markers, false)], on)
}

/// A watch's own markers' folder name, unique to this process and watch:
/// its ID, the time, and a count (#1435).
fn own_folder() -> String {
    static WATCHES: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{:x}-{nanos:x}-{}",
        std::process::id(),
        WATCHES.fetch_add(1, Ordering::Relaxed)
    )
}

/// Asks for a full check, for `why`, unless one is asked for already:
/// the first reason stands until [`Watch::changes`] takes it. A full
/// check reads every file whatever its reason, so keeping the first
/// changes no answer, only what `daemon status` says, and it is the cause:
/// FSEvents may deliver, after the watch started, an event for the
/// project folder made just before it (issue #198).
fn full(s: &mut Seen, why: &'static str) {
    s.all.get_or_insert(why);
}

/// Notes what an event says of `path`: a marker's number and ID, a path
/// in the project `keep` accepts (counted late if it comes from before the
/// last barrier), or the project folder itself.
fn note(
    s: &mut Seen,
    path: &Path,
    from: Origin,
    roots: &[PathBuf],
    marks: &[PathBuf],
    keep: fn(&str) -> bool,
) {
    if let Some(name) = marks.iter().find_map(|m| path.strip_prefix(m).ok()) {
        if let Some(n) = name.to_str().and_then(|n| n.parse::<u64>().ok())
            && n > s.marker
            && n <= s.made
        {
            s.marker = n;
            s.marker_id = from.id;
        }
        return;
    }
    let Some(rel) = roots.iter().find_map(|r| path.strip_prefix(r).ok()) else {
        return;
    };
    let rel: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if rel.is_empty() {
        full(s, "the project folder itself changed");
        return;
    }
    let rel = rel.join("/");
    if keep(&rel) {
        if from.id != 0 && from.id <= s.barrier_id {
            s.late += 1;
        }
        #[cfg(test)]
        if from.id != 0 {
            s.ids
                .entry(rel.clone())
                .and_modify(|i| *i = (*i).min(from.id))
                .or_insert(from.id);
        }
        s.paths.insert(rel);
    }
}

/// A watch's counts for `daemon status`: full checks and why the last
/// was, files that events missed and a full check found, events that came
/// late (#1389), what the barrier took, and whether the folder is watched
/// at all.
#[derive(Clone, Debug, Default)]
pub struct WatchStats {
    pub full: u64,
    pub narrowed: u64,
    /// Writing checks where events can come late: every file, with no
    /// barrier (ryucad 52.G, #1750).
    pub writes: u64,
    pub missed: u64,
    /// Project events heard after their request's barrier ([`Watch::late`]).
    pub late: u64,
    /// The time [`Watch::changes`] took, summed, and the longest: what the
    /// barrier costs a request.
    pub barrier: Duration,
    pub barrier_max: Duration,
    /// How many [`Watch::changes`] there were.
    pub barriers: u64,
    pub last_full: Option<&'static str>,
}

/// `d` in milliseconds, to the microsecond.
fn ms(d: Duration) -> f64 {
    d.as_micros() as f64 / 1000.0
}

impl WatchStats {
    /// One [`Watch::changes`] that took `d`.
    pub fn add_barrier(&mut self, d: Duration) {
        self.barrier += d;
        self.barrier_max = self.barrier_max.max(d);
        self.barriers += 1;
    }

    pub fn to_json(&self, unavailable: Option<&str>) -> serde_json::Value {
        let mut v = serde_json::json!({
            "watching": unavailable.is_none(),
            "full_checks": self.full,
            "narrowed_checks": self.narrowed,
            "write_checks": self.writes,
            "missed": self.missed,
            "late": self.late,
            "barrier_ms": ms(self.barrier),
            "barrier_max_ms": ms(self.barrier_max),
            "barriers": self.barriers,
        });
        if let Some(why) = self.last_full {
            v["last_full"] = serde_json::json!(why);
        }
        if let Some(why) = unavailable {
            v["unavailable"] = serde_json::json!(why);
            v["code"] = serde_json::json!(ryu_doc::error::Code::WatchUnavailable);
        }
        v
    }
}

/// When a watched session checks every file anyway: at most this long
/// after its last full check, as a safety net.
pub const RESCAN: Duration = Duration::from_secs(60);

/// How long a check before a request waits in all for files that are gone
/// to be back, before it takes them for deleted (#2779).
const BACK: Duration = Duration::from_millis(100);
/// How long it waits between two looks for them.
const BACK_WAIT: Duration = Duration::from_millis(10);

/// A file read: its path, its time and length from before that, its bytes.
type Read = (PathBuf, Option<SystemTime>, u64, Vec<u8>);

/// Looks for the files in `gone` every [`BACK_WAIT`] until all are back or
/// nothing is `left`, adding each that is back to `there`, and gives those
/// that stayed away. However many there are, they share the wait.
fn come_back(
    root: &Path,
    mut gone: Vec<PathBuf>,
    there: &mut Vec<Read>,
    listed_at: ListAt,
    left: &mut Duration,
) -> Result<Vec<PathBuf>> {
    use rayon::prelude::*;
    // There, but no longer one of the project's: not waited for.
    let mut dropped = Vec::new();
    if gone.is_empty() || left.is_zero() {
        return Ok(gone);
    }
    loop {
        let started = Instant::now();
        let looks: Vec<(PathBuf, Option<Read>, bool)> = gone
            .into_par_iter()
            .map(|path| {
                let exists = || fs::symlink_metadata(&path).is_ok();
                if !exists() {
                    return Ok((path, None, false));
                }
                let back = listed_at(&relative(root, &path))?
                    .into_iter()
                    .find(|(p, _)| *p == path);
                // Its stamp is from before it is read: written again after
                // that, it is read again.
                let read = match back {
                    Some((_, m)) => match fs::read(&path) {
                        Ok(bytes) => Some((path.clone(), m.modified().ok(), m.len(), bytes)),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(e) => return Err(Error::io(&path, &e)),
                    },
                    None => None,
                };
                let other = read.is_none() && exists();
                Ok((path, read, other))
            })
            .collect::<Result<_>>()?;
        gone = Vec::new();
        for (path, read, other) in looks {
            match read {
                Some(read) => there.push(read),
                None if other => dropped.push(path),
                None => gone.push(path),
            }
        }
        if gone.is_empty() || left.is_zero() {
            break;
        }
        #[cfg(feature = "testing")]
        ryu_doc::testing::write_anew(&gone);
        let waited = wait_for_it(started, (*left).min(BACK_WAIT));
        *left = left.saturating_sub(waited);
    }
    gone.extend(dropped);
    Ok(gone)
}

/// Waits for `wait`, and gives how long it has been since `started`.
fn wait_for_it(started: Instant, wait: Duration) -> Duration {
    // A test counts its waits, and time stands still in it otherwise.
    #[cfg(test)]
    if tests::WAITS.with_borrow_mut(|w| w.as_mut().map(|f| f()).is_some()) {
        return wait;
    }
    std::thread::sleep(wait);
    started.elapsed()
}

/// Each entry in `dir` with its metadata, following symlinks, in name
/// order; empty when `dir` doesn't exist. An entry gone by the time it is
/// looked at is left out. The file system's own order isn't stable: a file
/// written again (renamed over) can move in it. A directory listing says what each entry is (and on Windows gives
/// its size and time) without opening it, so checking a project costs at
/// most one `stat` per file.
pub fn read_dir(dir: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io(dir, &e)),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(dir, &e))?;
        let path = entry.path();
        let meta = match entry.file_type() {
            Ok(t) if t.is_symlink() => fs::metadata(&path),
            Ok(_) => entry.metadata(),
            Err(e) => Err(e),
        };
        match meta {
            Ok(m) => out.push((path, m)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io(&path, &e)),
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(dir: &Path) -> Vec<(PathBuf, fs::Metadata)> {
        read_dir(dir)
            .unwrap()
            .into_iter()
            .filter(|(_, m)| m.is_file())
            .collect()
    }

    #[test]
    fn scans_see_created_modified_and_deleted_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a"), "1").unwrap();
        fs::write(root.join("b"), "2").unwrap();
        let mut s = Stamps::default();
        assert_eq!(
            s.scan(root, listed(root)).unwrap(),
            [("a".to_owned(), "created"), ("b".to_owned(), "created")]
        );
        assert!(s.scan(root, listed(root)).unwrap().is_empty());
        // The same size and a time too recent to trust: read again.
        fs::write(root.join("a"), "3").unwrap();
        fs::remove_file(root.join("b")).unwrap();
        assert_eq!(
            s.scan(root, listed(root)).unwrap(),
            [("a".to_owned(), "modified"), ("b".to_owned(), "deleted")]
        );
        assert_eq!(
            *s.snapshot(),
            Files::from([("a".into(), b"3".as_slice().into())])
        );
        assert_eq!(s.bytes(&root.join("a")), Some(&b"3"[..]));
        assert_eq!(s.paths_from(root).count(), 1);
    }

    /// #1279: a write's temporary, listed in the middle of the write and
    /// renamed away before it is read, is never read or tracked.
    #[test]
    fn a_writes_temporary_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.json"), "1").unwrap();
        let tmp = root.join(ryu_doc::source::temporary_name("b.json"));
        fs::write(&tmp, "2").unwrap();
        // Listed with the temporary there, then the write ends.
        let files = listed(root);
        fs::rename(&tmp, root.join("b.json")).unwrap();
        let mut s = Stamps::default();
        assert_eq!(
            s.scan(root, files).unwrap(),
            [("a.json".to_owned(), "created")]
        );
        assert_eq!(
            s.scan(root, listed(root)).unwrap(),
            [("b.json".to_owned(), "created")]
        );
        assert_eq!(s.paths_from(root).count(), 2);
    }

    /// `path`'s modification time set to `t`.
    fn set_modified(path: &Path, t: SystemTime) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    /// Now, to the whole second, as a coarse file system stamps.
    fn whole_second_now() -> SystemTime {
        let d = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap();
        SystemTime::UNIX_EPOCH + Duration::from_secs(d.as_secs())
    }

    /// #1050: a file with a sub-second time, unchanged and older than the
    /// fine window, isn't read again: under the 2 s window every scan
    /// within 2 s of a write read every file the write left.
    #[test]
    fn an_unchanged_fine_grained_file_is_trusted_after_the_fine_window() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.json");
        fs::write(&a, b"{}").unwrap();
        let t = SystemTime::now() - RACY_FINE - Duration::from_millis(50);
        // A sub-second part, whatever the clock gave.
        let t = match t
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
        {
            0 => t - Duration::from_nanos(100),
            _ => t,
        };
        set_modified(&a, t);
        let mut s = Stamps::default();
        s.scan(dir.path(), read_dir(dir.path()).unwrap()).unwrap();
        assert_eq!(s.last_reads(), 1);
        for _ in 0..3 {
            assert!(
                s.scan(dir.path(), read_dir(dir.path()).unwrap())
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(s.last_reads(), 0);
        }
        // Changed, it is read again, and its change seen.
        fs::write(&a, b"{\"a\":1}").unwrap();
        let c = s.scan(dir.path(), read_dir(dir.path()).unwrap()).unwrap();
        assert_eq!(c, vec![("a.json".to_owned(), "modified")]);
        assert_eq!(s.last_reads(), 1);
    }

    /// #2779: an editor's temporary file, renamed over the file it saves
    /// after the folder was listed, failed the request with `io`.
    #[test]
    fn a_file_gone_since_it_was_listed_is_as_one_never_listed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (a, b, tmp) = (root.join("a"), root.join("b"), root.join("a.x"));
        fs::write(&a, "1").unwrap();
        fs::write(&b, "1").unwrap();
        let save = |text: &str| {
            fs::write(&tmp, text).unwrap();
            // Read whatever its stamp.
            set_modified(&b, SystemTime::now() + Duration::from_secs(3600));
            let listed = read_dir(root).unwrap();
            assert_eq!(listed.len(), 3);
            fs::rename(&tmp, &a).unwrap();
            listed
        };
        let mut s = Stamps::default();
        let first = s.scan(root, save("22")).unwrap();
        let (new, old) = ("created", "modified");
        assert_eq!(first, [("a".to_owned(), new), ("b".to_owned(), new)]);
        assert_eq!(s.scan(root, save("333")).unwrap(), [("a".to_owned(), old)]);
        assert_eq!(s.bytes(&a), Some(&b"333"[..]));
    }

    std::thread_local! {
        /// Run in place of each wait for a file to be back.
        pub(super) static WAITS: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// `f`, with `back` written over `path` at the third wait for a file,
    /// if there is one; and how many waits there were.
    pub(super) fn waited<T>(
        path: &Path,
        back: Option<&'static str>,
        f: impl FnOnce() -> T,
    ) -> (T, u32) {
        let n = std::rc::Rc::new(std::cell::Cell::new(0));
        let (seen, path) = (std::rc::Rc::clone(&n), path.to_path_buf());
        WAITS.set(Some(Box::new(move || {
            seen.set(seen.get() + 1);
            if let (3, Some(text)) = (seen.get(), back) {
                fs::write(&path, text).unwrap();
            }
        })));
        let out = f();
        WAITS.set(None);
        (out, n.get())
    }

    /// #2779: a tool that saves a file by deleting it and writing it again
    /// never makes the project look as if it had no such file; one that
    /// stays away is deleted, and one that was never the project's is not
    /// waited for.
    #[test]
    fn a_file_deleted_and_written_again_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (a, x) = (root.join("a"), root.join("x"));
        fs::write(&a, "1").unwrap();
        let listed = read_dir(root).unwrap();
        fs::remove_file(&a).unwrap();
        let mut s = Stamps {
            left: BACK,
            ..Stamps::default()
        };
        let (got, n) = waited(&a, Some("22"), || s.scan(root, listed).unwrap());
        assert_eq!((got, n), (vec![("a".to_owned(), "created")], 3));
        for (back, text, how, waits) in [
            (Some("333"), Some(&b"333"[..]), "modified", 3),
            (None, None, "deleted", 10),
        ] {
            fs::write(&a, "4444").unwrap();
            fs::write(&x, "x").unwrap();
            let listed = read_dir(root).unwrap();
            fs::remove_file(&a).unwrap();
            fs::remove_file(&x).unwrap();
            s.left = BACK;
            let (got, n) = waited(&a, back, || s.scan(root, listed).unwrap());
            assert_eq!((got, n), (vec![("a".to_owned(), how)], waits));
            assert_eq!(s.bytes(&a), text);
        }
        // Nor is an editor's temporary file, which is gone for good.
        fs::write(&a, "1").unwrap();
        s.scan(root, read_dir(root).unwrap()).unwrap();
        fs::write(&x, "x").unwrap();
        let listed = read_dir(root).unwrap();
        fs::remove_file(&x).unwrap();
        s.left = BACK;
        let (got, n) = waited(&a, None, || s.scan(root, listed).unwrap());
        assert_eq!((got.len(), n), (0, 0));
    }

    /// #1050: a time in whole seconds may be a coarse file system's, so
    /// within 2 s of it the file is read on every scan; older, trusted.
    #[test]
    fn a_whole_second_time_stays_racy_for_two_seconds() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.json"), dir.path().join("b.json"));
        fs::write(&a, b"{}").unwrap();
        fs::write(&b, b"{}").unwrap();
        // `a` under a second old, `b` three seconds old.
        let now = whole_second_now();
        set_modified(&a, now);
        set_modified(&b, now - Duration::from_secs(3));
        let mut s = Stamps::default();
        s.scan(dir.path(), read_dir(dir.path()).unwrap()).unwrap();
        assert_eq!(s.last_reads(), 2);
        s.scan(dir.path(), read_dir(dir.path()).unwrap()).unwrap();
        assert_eq!(s.last_reads(), 1);
        assert!(s.bytes(&a).is_some());
    }

    /// A time later than the scan's own clock (skew, or a stamp in the
    /// future) is never trusted, whatever its resolution.
    #[test]
    fn a_time_in_the_future_is_never_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.json"), dir.path().join("b.json"));
        fs::write(&a, b"{}").unwrap();
        fs::write(&b, b"{}").unwrap();
        set_modified(&a, whole_second_now() + Duration::from_secs(60));
        set_modified(
            &b,
            whole_second_now() + Duration::from_secs(60) + Duration::from_millis(250),
        );
        let mut s = Stamps::default();
        s.scan(dir.path(), read_dir(dir.path()).unwrap()).unwrap();
        for _ in 0..3 {
            s.scan(dir.path(), read_dir(dir.path()).unwrap()).unwrap();
            assert_eq!(s.last_reads(), 2);
        }
    }

    #[test]
    fn a_snapshot_is_shared_until_a_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a"), "1").unwrap();
        fs::write(root.join("b"), "2").unwrap();
        let mut s = Stamps::default();
        s.scan(root, listed(root)).unwrap();
        let held = s.snapshot();
        // Nothing changed: the same map, not a copy.
        assert!(Arc::ptr_eq(&held, &s.snapshot()));
        fs::write(root.join("a"), "33").unwrap();
        fs::remove_file(root.join("b")).unwrap();
        fs::write(root.join("c"), "4").unwrap();
        s.scan(root, listed(root)).unwrap();
        // What was held is as it was; the stamps' own copy moved on.
        let file = |c: &str| -> Bytes { c.as_bytes().into() };
        assert_eq!(
            *held,
            Files::from([("a".into(), file("1")), ("b".into(), file("2"))])
        );
        assert_eq!(
            *s.snapshot(),
            Files::from([("a".into(), file("33")), ("c".into(), file("4"))])
        );
        assert!(!Arc::ptr_eq(&held, &s.snapshot()));
    }

    #[test]
    fn listings_come_in_name_order() {
        // Directory order depends on the file system, and a file written
        // again by renaming over it can move: callers compare listings.
        let dir = tempfile::tempdir().unwrap();
        let names: Vec<String> = (0..64).rev().map(|i| format!("f{i:02}")).collect();
        for n in &names {
            fs::write(dir.path().join(n), n).unwrap();
        }
        let tmp = dir.path().join("tmp");
        fs::write(&tmp, "again").unwrap();
        fs::rename(&tmp, dir.path().join("f00")).unwrap();
        let got: Vec<PathBuf> = read_dir(dir.path())
            .unwrap()
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        let mut sorted = got.clone();
        sorted.sort();
        assert_eq!(got.len(), 64);
        assert_eq!(got, sorted);
    }

    #[test]
    fn frozen_stamps_hash_as_their_files() {
        let files = Files::from([
            ("x/y".into(), b"1".as_slice().into()),
            ("z".into(), Bytes::from(Vec::new())),
        ]);
        let root = Path::new("/r");
        let s = Stamps::frozen(root, files.clone());
        assert_eq!(*s.snapshot(), files);
        assert_eq!(s.digest(), Stamps::frozen(root, files).digest());
        assert_ne!(s.digest(), Stamps::default().digest());
        assert!(read_dir(Path::new("/no/such/folder")).unwrap().is_empty());
    }

    #[test]
    fn a_narrowed_scan_checks_only_what_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("x")).unwrap();
        for f in ["a", "x/b", "x/c"] {
            fs::write(root.join(f), "1").unwrap();
        }
        let mut s = Stamps::default();
        let all = |root: &Path| {
            let mut out = listed(root);
            out.extend(listed(&root.join("x")));
            out
        };
        assert_eq!(s.scan(root, all(root)).unwrap().len(), 3);
        // Under x: b deleted, c changed. a changed too, but nothing named
        // it, so it isn't looked at.
        fs::remove_file(root.join("x/b")).unwrap();
        fs::write(root.join("x/c"), "22").unwrap();
        fs::write(root.join("a"), "22").unwrap();
        let changes = s
            .scan_under(root, listed(&root.join("x")), &[root.join("x")])
            .unwrap();
        assert_eq!(
            changes,
            [
                ("x/b".to_owned(), "deleted"),
                ("x/c".to_owned(), "modified")
            ]
        );
        assert_eq!(s.bytes(&root.join("a")), Some(&b"1"[..]));
        // A file named twice is checked once.
        let twice = [listed(root), listed(root)].concat();
        assert_eq!(
            s.scan_under(root, twice, &[root.join("a")]).unwrap(),
            [("a".to_owned(), "modified")]
        );
    }

    fn keep_all(_: &str) -> bool {
        true
    }

    fn paths(c: Changes) -> BTreeSet<String> {
        match c {
            Changes::Paths(p) => p,
            Changes::All(why) => panic!("everything: {why}"),
        }
    }

    /// A file this process wrote is named whatever events say: here the
    /// watch keeps no project event at all, as when FSEvents hands the
    /// marker's event over before the file's (issue #263).
    #[test]
    fn this_process_s_own_writes_are_named_without_events() {
        let dir = tempfile::tempdir().unwrap();
        let (root, marks) = (dir.path().join("p"), dir.path().join("m"));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let mut w = Watch::start(&root, &marks, |_| false).unwrap();
        assert_eq!(w.changes(), Changes::All("the watch started"));
        ryu_doc::source::write_atomic(&root.join("a.json"), b"{}").unwrap();
        assert_eq!(paths(w.changes()), BTreeSet::from(["a.json".to_owned()]));
        ryu_doc::source::remove_file(&root.join("a.json")).unwrap();
        assert_eq!(paths(w.changes()), BTreeSet::from(["a.json".to_owned()]));
        assert!(paths(w.changes()).is_empty());
    }

    #[test]
    fn a_watch_names_a_write_made_just_before_it_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("parts/a")).unwrap();
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        assert_eq!(w.changes(), Changes::All("the watch started"));
        assert!(paths(w.changes()).is_empty());
        // A write, then at once the question: every time.
        for k in 0..200 {
            let f = format!("parts/a/f{}.json", k % 7);
            fs::write(root.join(&f), k.to_string()).unwrap();
            let got = paths(w.changes());
            assert!(got.contains(&f), "{k}: {got:?}");
        }
    }

    /// #1435: a watch started again on the same project and markers, after
    /// the last one made 110 markers, names every write made just before it
    /// is asked: the field's daemon restart in one process (`--ignored`;
    /// macOS's proof, where the old markers' removal comes as events).
    #[test]
    #[ignore]
    fn a_restarted_watch_waits_for_its_own_markers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(&root).unwrap();
        let marks = dir.path().join("marks");
        let mut old = Watch::start(&root, &marks, keep_all).unwrap();
        for _ in 0..110 {
            let _ = old.changes();
        }
        drop(old);
        let mut w = Watch::start(&root, &marks, keep_all).unwrap();
        assert_eq!(w.changes(), Changes::All("the watch started"));
        let mut missed = Vec::new();
        for k in 0..200 {
            let f = format!("f{}.json", k % 7);
            fs::write(root.join(&f), k.to_string()).unwrap();
            if !paths(w.changes()).contains(&f) {
                missed.push(k);
            }
        }
        assert!(missed.is_empty(), "missed rounds {missed:?}");
    }

    /// The same race as `a_watch_names_a_write_made_just_before_it_is_asked`,
    /// with FSEvents flushed after the marker (#1389). Elsewhere the switch
    /// changes nothing.
    #[test]
    fn a_flushing_watch_names_a_write_made_just_before_it_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("parts/a")).unwrap();
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        w.flush(true);
        assert_eq!(w.changes(), Changes::All("the watch started"));
        for k in 0..200 {
            let f = format!("parts/a/f{}.json", k % 7);
            fs::write(root.join(&f), k.to_string()).unwrap();
            let got = paths(w.changes());
            assert!(got.contains(&f), "{k}: {got:?}");
        }
    }

    /// ryucad 40: a marker made by a rename is heard by its new name, and
    /// its temporary is never taken for a marker.
    #[test]
    fn a_rename_marker_names_a_write_made_just_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("parts/a")).unwrap();
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        w.marker(Marker::Rename);
        assert_eq!(w.changes(), Changes::All("the watch started"));
        for k in 0..200 {
            let f = format!("parts/a/f{}.json", k % 7);
            fs::write(root.join(&f), k.to_string()).unwrap();
            let got = paths(w.changes());
            assert!(got.contains(&f), "{k}: {got:?}");
        }
        assert!(!w.markers.join("t").exists());
    }

    /// #1435: a marker this watch never made (the last daemon's, heard as
    /// the new watch empties its folder) doesn't pass a barrier.
    #[test]
    fn a_stale_marker_doesn_t_pass_a_barrier() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(&root).unwrap();
        let marks = dir.path().join("marks");
        let mut w = Watch::start(&root, &marks, keep_all).unwrap();
        assert_eq!(w.changes(), Changes::All("the watch started"));
        // The old daemon's marker 110, beside this watch's folder and in
        // it: heard before the next barrier's own marker.
        fs::write(marks.join("110"), b"").unwrap();
        fs::write(w.markers.join("110"), b"").unwrap();
        for k in 0..20 {
            let f = format!("f{k}.json");
            fs::write(root.join(&f), "1").unwrap();
            assert!(paths(w.changes()).contains(&f), "{k}");
            let s = w.seen.0.lock().unwrap();
            assert!(
                s.marker <= w.next,
                "{k}: marker {} next {}",
                s.marker,
                w.next
            );
        }
    }

    /// A marker that can't be made, either way, asks for a full check.
    #[test]
    fn a_marker_that_cant_be_made_asks_for_a_full_check() {
        for kind in [Marker::Create, Marker::Rename, Marker::Both] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("p");
            fs::create_dir_all(&root).unwrap();
            let marks = dir.path().join("marks");
            let mut w = Watch::start(&root, &marks, keep_all).unwrap();
            w.marker(kind);
            // Marker 1's name taken by a folder with a file in it: neither
            // a write nor a rename can make it.
            fs::create_dir_all(w.markers.join("1/x")).unwrap();
            assert_eq!(
                w.changes(),
                Changes::All("its marker couldn't be written"),
                "{kind:?}"
            );
            // Its first round failed, so nothing was heard, and the marker
            // made twice never wrote its second marker's `t`.
            assert!(w.heard.is_empty(), "{kind:?}");
            if kind == Marker::Both {
                assert!(!w.markers.join("t").exists());
            }
        }
    }

    /// ryucad 47: a marker made twice whose rename fails, after its
    /// created marker was heard, asks for a full check.
    #[test]
    fn a_marker_made_twice_whose_rename_fails_asks_for_a_full_check() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(&root).unwrap();
        let marks = dir.path().join("marks");
        let mut w = Watch::start(&root, &marks, keep_all).unwrap();
        w.marker(Marker::Both);
        // Marker 1 is created; marker 2's name is a folder with a file in
        // it, so `t` can't be renamed to it.
        fs::create_dir_all(w.markers.join("2/x")).unwrap();
        assert_eq!(w.changes(), Changes::All("its marker couldn't be written"));
        assert_eq!(w.heard.len(), 1, "{:?}", w.heard);
        assert_eq!(w.heard[0].0, 1);
    }

    /// ryucad 47: each kind of marker is the rounds a barrier makes: one
    /// where every path shares an event queue, two on Windows.
    #[test]
    fn each_marker_kind_is_its_rounds() {
        let once = if cfg!(windows) { 2 } else { 1 };
        assert_eq!(Marker::Create.rounds(), vec![Make::Create; once]);
        assert_eq!(Marker::Rename.rounds(), vec![Make::Rename; once]);
    }

    /// ryucad 47: the marker made twice is a created marker, then a
    /// renamed one; every kind is named as its variables take it.
    #[test]
    fn a_marker_made_twice_is_a_create_then_a_rename() {
        assert_eq!(Marker::Both.rounds(), [Make::Create, Make::Rename]);
        for m in [Marker::Create, Marker::Rename, Marker::Both] {
            assert_eq!(Marker::parse(m.name()), Some(m));
        }
        assert_eq!(Marker::Both.name(), "both");
        assert_eq!(Marker::parse("t"), None);
    }

    /// ryucad 47: macOS's marker is made twice, proved on an Intel and an
    /// Apple Silicon Mac; Linux and Windows create theirs.
    #[test]
    fn the_platform_s_marker() {
        let want = if cfg!(target_os = "macos") {
            Marker::Both
        } else {
            Marker::Create
        };
        assert_eq!(Marker::DEFAULT, want);
    }

    /// ryucad 47: a marker made twice names a write made just before it,
    /// hears both its markers (the created one first), takes the second's
    /// ID as its barrier, and leaves only that marker behind.
    #[test]
    fn a_marker_made_twice_names_a_write_made_just_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("parts/a")).unwrap();
        let marks = dir.path().join("marks");
        let mut w = Watch::start(&root, &marks, keep_all).unwrap();
        w.marker(Marker::Both);
        assert_eq!(w.changes(), Changes::All("the watch started"));
        for k in 0..200 {
            let f = format!("parts/a/f{}.json", k % 7);
            fs::write(root.join(&f), k.to_string()).unwrap();
            let got = paths(w.changes());
            assert!(got.contains(&f), "{k}: {got:?}");
            let [(a, ia), (b, ib)] = w.heard[..] else {
                panic!("{k}: heard {:?}", w.heard);
            };
            assert_eq!(b, a + 1, "{k}");
            if cfg!(target_os = "macos") {
                assert!(ib > ia, "{k}: {:?}", w.heard);
            }
            assert_eq!(w.seen.0.lock().unwrap().barrier_id, ib, "{k}");
        }
        let left: Vec<_> = fs::read_dir(&w.markers)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(left, [w.next.to_string()]);
    }

    /// ryucad 40: a traced watch writes a line when it starts, one for each
    /// event and one for each barrier, with the paths it took.
    #[test]
    fn a_traced_watch_writes_its_events_and_barriers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(&root).unwrap();
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        let log = dir.path().join("trace.txt");
        w.trace_to(&log);
        assert_eq!(w.changes(), Changes::All("the watch started"));
        fs::write(root.join("a.json"), "1").unwrap();
        assert!(paths(w.changes()).contains("a.json"));
        let text = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.iter().all(|l| l.starts_with('w')), "{text}");
        assert!(
            lines[0].contains(" start root=")
                && lines[0].ends_with(&format!(" marker={}", Marker::DEFAULT.name())),
            "{text}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains(" event id=") && l.ends_with("a.json")),
            "{text}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains(" barrier marker=") && l.ends_with("full=the watch started")),
            "{text}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains(" barrier marker=") && l.contains("\"a.json\"")),
            "{text}"
        );
    }

    /// ryucad 47: a traced marker made twice names both its markers and
    /// their IDs in each barrier line.
    #[test]
    fn a_traced_marker_made_twice_names_both_markers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(&root).unwrap();
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        w.marker(Marker::Both);
        let log = dir.path().join("trace.txt");
        w.trace_to(&log);
        assert_eq!(w.changes(), Changes::All("the watch started"));
        fs::write(root.join("a.json"), "1").unwrap();
        assert!(paths(w.changes()).contains("a.json"));
        let text = fs::read_to_string(&log).unwrap();
        assert!(
            text.lines().next().unwrap().ends_with(" marker=both"),
            "{text}"
        );
        assert!(
            text.lines()
                .any(|l| l.contains(" barrier marker=1,2 id=")
                    && l.ends_with("full=the watch started")),
            "{text}"
        );
        assert!(
            text.lines()
                .any(|l| l.contains(" barrier marker=3,4 id=") && l.contains("\"a.json\"")),
            "{text}"
        );
    }

    /// A trace file that can't be opened traces nothing and fails nothing.
    #[test]
    fn a_trace_that_cant_be_opened_traces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(&root).unwrap();
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        w.trace_to(&dir.path().join("no/such/folder/trace.txt"));
        assert_eq!(w.changes(), Changes::All("the watch started"));
        assert!(!dir.path().join("no").exists());
    }

    #[test]
    fn the_first_reason_for_a_full_check_stands_until_it_is_taken() {
        // What FSEvents may deliver after the watch started: an event for
        // the project folder, made just before it (issue #198).
        let (root, marks) = (PathBuf::from("p"), PathBuf::from("m"));
        let seen = |all| Seen {
            all,
            ..Seen::default()
        };
        let (roots, markers) = (std::slice::from_ref(&root), std::slice::from_ref(&marks));
        let mut s = seen(Some("the watch started"));
        note(&mut s, &root, Origin::default(), roots, markers, keep_all);
        assert_eq!(s.all, Some("the watch started"));
        // With none pending, the folder's own event asks for one.
        let mut s = seen(None);
        note(&mut s, &root, Origin::default(), roots, markers, keep_all);
        assert_eq!(s.all, Some("the project folder itself changed"));
        full(&mut s, "file events overflowed");
        assert_eq!(s.all, Some("the project folder itself changed"));
    }

    #[test]
    fn watch_stats_say_what_barriers_cost() {
        let mut w = WatchStats::default();
        w.add_barrier(Duration::from_micros(1500));
        w.add_barrier(Duration::from_micros(500));
        w.late = 2;
        let v = w.to_json(None);
        assert_eq!(v["late"], 2);
        assert_eq!(v["barrier_ms"], 2.0);
        assert_eq!(v["barrier_max_ms"], 1.5);
    }

    /// #1389: a project event at or below the last barrier's marker ID,
    /// heard after that barrier, came late, this process's own included
    /// (the stream doesn't ask FSEvents to mark them).
    /// Events without an ID (Linux, Windows) and markers never count.
    #[test]
    fn events_older_than_the_last_barrier_are_counted_late() {
        let (root, marks) = (PathBuf::from("p"), PathBuf::from("m"));
        let (roots, markers) = (std::slice::from_ref(&root), std::slice::from_ref(&marks));
        let mut s = Seen {
            barrier_id: 10,
            made: 3,
            ..Seen::default()
        };
        let at = |id| Origin { id, flags: 0 };
        note(&mut s, &root.join("a"), at(9), roots, markers, keep_all);
        assert_eq!(s.late, 1);
        note(&mut s, &root.join("b"), at(11), roots, markers, keep_all);
        note(&mut s, &root.join("c"), at(10), roots, markers, keep_all);
        note(
            &mut s,
            &root.join("d"),
            Origin::default(),
            roots,
            markers,
            keep_all,
        );
        assert_eq!(s.late, 2);
        assert_eq!(s.paths.len(), 4);
        // A marker's event: its number and its ID, the newest only.
        note(&mut s, &marks.join("3"), at(20), roots, markers, keep_all);
        note(&mut s, &marks.join("2"), at(21), roots, markers, keep_all);
        assert_eq!((s.marker, s.marker_id), (3, 20));
        // A marker above the last one made isn't this watch's (#1435).
        note(&mut s, &marks.join("4"), at(22), roots, markers, keep_all);
        assert_eq!((s.marker, s.marker_id), (3, 20));
        assert_eq!(s.late, 2);
    }

    #[test]
    fn a_watch_names_renames_and_folders_replaced() {
        // #925: on a Windows runner this hung until nextest's 300 s,
        // silently. The body runs on a thread naming each step it
        // reaches, so a hang fails in a minute naming the call it hung in.
        let (tx, rx) = std::sync::mpsc::channel::<&'static str>();
        let body = std::thread::spawn(move || watch_names_renames_and_folders_replaced(&tx));
        let mut last = "start";
        loop {
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok("done") => break,
                Ok(step) => last = step,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    panic!("#925: stuck after {last}")
                }
            }
        }
        body.join().unwrap();
    }

    fn watch_names_renames_and_folders_replaced(step: &std::sync::mpsc::Sender<&'static str>) {
        let say = |s| step.send(s).ok();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("parts/a")).unwrap();
        fs::write(root.join("parts/a/x.json"), "1").unwrap();
        say("the watch starting");
        let mut w =
            Watch::start(&root, &dir.path().join("marks"), |p| p.starts_with("parts")).unwrap();
        say("the first changes");
        w.changes();
        say("the rename");
        fs::rename(root.join("parts/a/x.json"), root.join("parts/a/y.json")).unwrap();
        say("the rename's changes");
        let got = paths(w.changes());
        assert!(
            got.contains("parts/a/x.json") && got.contains("parts/a/y.json"),
            "{got:?}"
        );
        // What a checkout does to a folder: gone, and back with other files.
        say("the folder's removal");
        fs::remove_dir_all(root.join("parts")).unwrap();
        say("the folder made again");
        fs::create_dir_all(root.join("parts/b")).unwrap();
        fs::write(root.join("parts/b/z.json"), "2").unwrap();
        say("the replaced folder's changes");
        let got = paths(w.changes());
        assert!(got.contains("parts"), "{got:?}");
        // Outside what it keeps: nothing.
        say("a write outside");
        fs::write(root.join("notes.txt"), "3").unwrap();
        say("the outside write's changes");
        assert!(paths(w.changes()).is_empty());
        // The watch goes before its folder: a recursive
        // ReadDirectoryChangesW watch on a folder being removed is the
        // likeliest hang.
        say("the watch dropped");
        drop(w);
        say("the folder removed");
        drop(dir);
        say("done");
    }

    /// #755: a full check lists every folder, and a watch that heard its
    /// own opens (notify's inotify mask holds `IN_OPEN`) overflowed the
    /// kernel's queue (`max_queued_events`, 16,384 by default) at 20,000
    /// folders, two events a folder: every full check caused the next.
    /// Reading the project must raise no event at all.
    // Linux's own watcher (`linux`); macOS's and Windows's own elsewhere.
    #[cfg(target_os = "linux")]
    #[test]
    fn listing_and_reading_every_folder_raises_no_event() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        let folders = 20_000;
        for k in 0..folders {
            let d = root.join(format!("parts/p{:02}/f{k}", k % 50));
            fs::create_dir_all(&d).unwrap();
            if k % 10 == 0 {
                fs::write(d.join("x.json"), "1").unwrap();
            }
        }
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        assert_eq!(w.changes(), Changes::All("the watch started"));
        // Listed side by side, as ryucad lists a project's parts.
        fn walk(d: &Path) {
            use rayon::prelude::*;
            read_dir(d).unwrap().par_iter().for_each(|(p, m)| {
                if m.is_dir() {
                    walk(p);
                } else {
                    fs::read(p).unwrap();
                }
            });
        }
        for _ in 0..3 {
            walk(&root);
            assert!(paths(w.changes()).is_empty());
        }
        // Still hearing what changes.
        fs::write(root.join("parts/p00/f0/x.json"), "2").unwrap();
        assert!(paths(w.changes()).contains("parts/p00/f0/x.json"));
    }

    /// A folder made, moved within the project, and written into in its
    /// new place is still heard, and its old place not taken for it.
    // Linux's own watcher (`linux`); macOS's and Windows's own elsewhere.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_moved_inside_the_project_is_watched_where_it_went() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("parts")).unwrap();
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        w.changes();
        fs::create_dir_all(root.join("parts/a/features")).unwrap();
        let got = paths(w.changes());
        assert!(got.contains("parts/a"), "{got:?}");
        fs::write(root.join("parts/a/features/f.json"), "1").unwrap();
        let got = paths(w.changes());
        assert!(got.contains("parts/a/features/f.json"), "{got:?}");
        fs::rename(root.join("parts/a"), root.join("parts/b")).unwrap();
        let got = paths(w.changes());
        assert!(
            got.contains("parts/a") && got.contains("parts/b"),
            "{got:?}"
        );
        fs::write(root.join("parts/b/features/g.json"), "2").unwrap();
        assert_eq!(
            paths(w.changes()),
            BTreeSet::from(["parts/b/features/g.json".to_owned()])
        );
        // Moved out of the project and written there: nothing.
        fs::rename(root.join("parts/b"), dir.path().join("away")).unwrap();
        assert!(paths(w.changes()).contains("parts/b"));
        fs::write(dir.path().join("away/features/h.json"), "3").unwrap();
        assert!(paths(w.changes()).is_empty());
    }

    /// Far more changes than Windows holds between two reads (64 KB), made
    /// while the event thread is held up: each is named, or every file is
    /// checked. Under notify they were lost without a word on Windows.
    #[test]
    fn a_burst_past_the_buffer_is_never_missed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(&root).unwrap();
        let mut w = Watch::start(&root, &dir.path().join("marks"), keep_all).unwrap();
        assert_eq!(w.changes(), Changes::All("the watch started"));
        let seen = Arc::clone(&w.seen);
        let held = seen.0.lock().unwrap();
        let names: Vec<String> = (0..2000)
            .map(|k| format!("{}{k}.json", "n".repeat(80)))
            .collect();
        for n in &names {
            fs::write(root.join(n), "1").unwrap();
        }
        drop(held);
        if let Changes::Paths(p) = w.changes() {
            let missed = names.iter().filter(|n| !p.contains(*n)).count();
            assert_eq!(missed, 0, "of {} files", names.len());
        }
        // And it goes on naming single changes.
        fs::write(root.join("after.json"), "1").unwrap();
        if let Changes::Paths(p) = w.changes() {
            assert!(p.contains("after.json"), "{p:?}");
        }
    }

    #[test]
    fn a_folder_that_isnt_there_cant_be_watched() {
        let dir = tempfile::tempdir().unwrap();
        let why = Watch::start(&dir.path().join("gone"), &dir.path().join("m"), keep_all)
            .err()
            .unwrap();
        assert!(!why.is_empty());
    }
}
