//! A session's stamps and, in a daemon, its file events: the one check
//! every product's session makes before a request (ryucad 34, design
//! 1022), lifted from ryucad's and ryueda's sessions.

use super::{BACK, Bytes, Changes, Files, Stamps, Watch, WatchStats};
use ryu_doc::error::{Error, Result};
use ryu_doc::source::relative;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `rel` (relative, with `/`) as a path under `root`.
fn path_of(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s))
}

/// The variable that turns a product's file events off, every request
/// then checking every file: `RYUCAD_NO_WATCH` for `ryucad`.
pub fn no_watch_var(name: &str) -> String {
    format!("{}_NO_WATCH", name.to_ascii_uppercase())
}

/// What a product's session tracks, for a check that file events narrow.
pub trait Tracked {
    /// The product's name, in what the check logs and in
    /// [`no_watch_var`].
    const NAME: &'static str;

    /// The files directly in the root that [`Tracked::listed`] reads
    /// through a link, as `fs::metadata` does (ryuplm's manifest and
    /// `.gitattributes`, ryudfm's): [`Tracked::listed_at`] gives these
    /// through theirs. None by default.
    const ROOT_FILES: &'static [&'static str] = &[];

    /// Every tracked file under `root`, with its metadata: what a full
    /// check lists.
    fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>>;

    /// Whether `rel` (relative, with `/`) has the shape of a file
    /// [`Tracked::listed`] gives.
    fn tracks(rel: &str) -> bool;

    /// Whether an event at `rel` may concern a tracked file: `rel` is one,
    /// or a folder one may lie under. The watch keeps only these; what it
    /// drops only a full check sees.
    fn keep(rel: &str) -> bool;

    /// The tracked files at or under `rel`: a [`Tracked::ROOT_FILES`]
    /// file through its link, else the file itself when
    /// [`Tracked::tracks`] takes it, or the files under the folder it
    /// names that `tracks` takes, walking only folders [`Tracked::keep`]
    /// takes: [`walk_at`]. A product with a structured walk (ryucad's
    /// parts) or one that follows links everywhere (ryueda's) gives its
    /// own.
    fn listed_at(root: &Path, rel: &str) -> Result<Vec<(PathBuf, fs::Metadata)>> {
        if Self::ROOT_FILES.contains(&rel) {
            let path = path_of(root, rel);
            return Ok(fs::metadata(&path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| vec![(path, m)])
                .unwrap_or_default());
        }
        walk_at::<Self>(root, rel)
    }
}

/// The tracked files at or under `rel`, by `T`'s shapes: `rel` itself when
/// [`Tracked::tracks`] takes it, or the files under the folder it names
/// that `tracks` takes, walking only folders [`Tracked::keep`] takes.
/// Symlinks aren't followed, as ryuplm's, ryueda's and ryudfm's listings
/// don't below their root. Nothing when `rel` is gone. What
/// [`Tracked::listed_at`] gives unless a product says otherwise.
pub fn walk_at<T: Tracked + ?Sized>(
    root: &Path,
    rel: &str,
) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    let path = path_of(root, rel);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return Ok(Vec::new());
    };
    if meta.is_file() {
        return Ok(if T::tracks(rel) {
            vec![(path, meta)]
        } else {
            Vec::new()
        });
    }
    let mut out = Vec::new();
    if !meta.is_dir() {
        return Ok(out);
    }
    let mut stack = vec![(rel.to_owned(), path)];
    while let Some((rel, dir)) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(&dir, &e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(&dir, &e))?;
            // Gone since the folder was listed: as a scan would.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let r = format!("{rel}/{}", entry.file_name().to_string_lossy());
            if meta.is_dir() && T::keep(&r) {
                stack.push((r, entry.path()));
            } else if meta.is_file() && T::tracks(&r) {
                out.push((entry.path(), meta));
            }
        }
    }
    Ok(out)
}

/// How `T`'s listing, its shapes and its events filter disagree under
/// `root`, each said in a line; empty when they agree. Every product's
/// tests call it on a seeded project holding every kind of file it
/// tracks:
/// - every file under `root` that [`Tracked::tracks`] takes is what
///   [`Tracked::listed`] gives;
/// - [`Tracked::keep`] takes every listed file and each folder on the
///   way to it, so no change to one is dropped;
/// - [`Tracked::listed_at`] of each listed file gives that file, and of
///   each top-level name what the listing has at or under it.
pub fn disagreements<T: Tracked>(root: &Path) -> Result<Vec<String>> {
    let listed: BTreeSet<String> = T::listed(root)?
        .into_iter()
        .map(|(p, _)| relative(root, &p))
        .collect();
    let mut walked = BTreeSet::new();
    let mut stack = vec![(String::new(), root.to_path_buf())];
    while let Some((rel, dir)) = stack.pop() {
        for e in fs::read_dir(&dir).map_err(|e| Error::io(&dir, &e))? {
            let e = e.map_err(|e| Error::io(&dir, &e))?;
            let t = e.file_type().map_err(|x| Error::io(&e.path(), &x))?;
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if t.is_dir() {
                stack.push((r, e.path()));
            } else if t.is_file() && T::tracks(&r) {
                walked.insert(r);
            }
        }
    }
    // The walk follows no link; a link the listing gives (ryuplm's root
    // files) is the product's to follow, so only its shape is judged here.
    for r in &listed {
        let link = fs::symlink_metadata(path_of(root, r)).is_ok_and(|m| m.file_type().is_symlink());
        if link && T::tracks(r) {
            walked.insert(r.clone());
        }
    }
    let mut out: Vec<String> = Vec::new();
    out.extend(
        listed
            .difference(&walked)
            .map(|r| format!("listed, not tracked: {r}")),
    );
    out.extend(
        walked
            .difference(&listed)
            .map(|r| format!("tracked, not listed: {r}")),
    );
    for r in &listed {
        let mut at = String::new();
        for step in r.split('/') {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(step);
            if !T::keep(&at) {
                out.push(format!("events dropped at {at} (on the way to {r})"));
                break;
            }
        }
    }
    // Each listed file named by an event comes back by itself (#1177: a
    // linked root file listed but not given by `listed_at` was dropped).
    for r in &listed {
        let got: Vec<String> = T::listed_at(root, r)?
            .into_iter()
            .map(|(p, _)| relative(root, &p))
            .collect();
        if got != [r.as_str()] {
            out.push(format!("listed_at({r}) gives {got:?}"));
        }
    }
    let tops: BTreeSet<&str> = listed
        .iter()
        .map(|r| r.split('/').next().unwrap_or_default())
        .collect();
    for top in tops {
        let at: BTreeSet<String> = T::listed_at(root, top)?
            .into_iter()
            .map(|(p, _)| relative(root, &p))
            .collect();
        let under = format!("{top}/");
        let full: BTreeSet<String> = listed
            .iter()
            .filter(|r| *r == top || r.starts_with(&under))
            .cloned()
            .collect();
        if at != full {
            let more: Vec<_> = at.difference(&full).collect();
            let less: Vec<_> = full.difference(&at).collect();
            out.push(format!(
                "listed_at({top}) adds {more:?} and leaves out {less:?}"
            ));
        }
    }
    Ok(out)
}

/// A session's files by stamp and, in a daemon, the watch that narrows
/// their checks: ryucad's design 192 pattern, for every product.
pub struct Fresh {
    root: PathBuf,
    stamps: Stamps,
    /// `None` in process: every check is a full one.
    watching: Option<Watching>,
    /// Changes the stamps hold and no check has given its session, or
    /// that the session couldn't load ([`Fresh::owe`]): the next check
    /// gives them (#2366).
    owed: Vec<(String, &'static str)>,
    /// The last check failed, after it took the events that named its
    /// files: the next checks every file.
    failed: bool,
}

/// `path`'s change since a session last loaded it: `owed`, then `now`.
fn since(owed: &'static str, now: &'static str) -> &'static str {
    match (owed, now) {
        ("created", "modified") => "created",
        ("deleted", "created") => "modified",
        _ => now,
    }
}

/// `owed` and then `found`, one change a path, sorted.
fn joined(
    owed: Vec<(String, &'static str)>,
    found: Vec<(String, &'static str)>,
) -> Vec<(String, &'static str)> {
    if owed.is_empty() {
        return found;
    }
    let mut all: std::collections::BTreeMap<_, _> = owed.into_iter().collect();
    for (path, now) in found {
        let how = all.get(&path).map_or(now, |owed| since(owed, now));
        all.insert(path, how);
    }
    all.into_iter().collect()
}

/// Whether a narrowed check may trust events to name every change made
/// before the request: not on macOS, where FSEvents can hand over another
/// process's write after the request's marker (#1373). There a check for
/// a request that writes ([`next_check_writes`]) checks every file instead
/// (a stat each; only files whose stamp moved are read), waiting for no
/// marker (ryucad 52.G, #1750): the stamps alone settle it. Reads stay
/// narrowed: at 100,000 files the sweep
/// cost about 0.55 s a request on macOS, past ryuplm's bars, so a read
/// may still answer once from a write events haven't named yet (the
/// read-side half, left to a real FSEvents barrier). The watch still
/// runs: its counts show how often events would have misled.
pub const EVENTS_IN_ORDER: bool = !cfg!(target_os = "macos");

thread_local! {
    /// Whether the next [`Fresh::check`] on this thread is for a request
    /// that writes: a server asks and checks on the one thread.
    static WRITES_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Says the next [`Fresh::check`] on this thread is for a request that
/// writes: where events can come late ([`EVENTS_IN_ORDER`] false), that
/// check checks every file, so the write starts from the disk as it is.
/// A daemon's server calls it before bringing its session up to date for
/// a request that mutates; the next check takes it, whichever session's.
/// A stray one only costs a full stat sweep.
pub fn next_check_writes() {
    WRITES_NEXT.with(|w| w.set(true));
}

thread_local! {
    /// Whether this thread is in [`before_request`].
    static BEFORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `check`, a session brought up to date before a request or for
/// those watching it: a file of the project's that [`Fresh::check`] finds
/// gone is waited for, 100 ms in all, as some tools save a file by
/// deleting it and writing it again (#2779). No other check waits, so
/// what a request deletes itself costs it nothing.
pub fn before_request<T>(check: impl FnOnce() -> T) -> T {
    struct Was(bool);
    impl Drop for Was {
        fn drop(&mut self) {
            BEFORE.set(self.0);
        }
    }
    let _was = Was(BEFORE.replace(true));
    check()
}

/// A daemon's watch of its folder, or why it has none, and its counts.
struct Watching {
    watch: std::result::Result<Watch, String>,
    last_full: Instant,
    every: Duration,
    stats: WatchStats,
    /// [`EVENTS_IN_ORDER`], unless a test says otherwise.
    trust: bool,
}

/// [`Watch::changes`], with what it took and the watch's late count taken
/// into `stats` (#1389).
fn timed(watch: &mut Watch, stats: &mut WatchStats) -> Changes {
    let started = Instant::now();
    let changes = watch.changes();
    stats.add_barrier(started.elapsed());
    stats.late = watch.late();
    changes
}

/// Every file `T` tracks under `root`, checked against `stamps`.
fn scan<T: Tracked>(stamps: &mut Stamps, root: &Path) -> Result<Vec<(String, &'static str)>> {
    let under = [root.to_path_buf()];
    stamps.scan_waiting(root, T::listed(root)?, &under, &|r| T::listed_at(root, r))
}

impl Fresh {
    /// Every file `T` tracks under `root`, read.
    pub fn open<T: Tracked>(root: &Path) -> Result<Fresh> {
        // Every file is read now: drop what this process noted of them.
        let _ = ryu_doc::source::take_written(&[root.to_path_buf()]);
        let mut stamps = Stamps {
            left: BACK,
            ..Stamps::default()
        };
        scan::<T>(&mut stamps, root)?;
        stamps.left = Duration::ZERO;
        Ok(Fresh {
            root: root.to_path_buf(),
            stamps,
            watching: None,
            owed: Vec::new(),
            failed: false,
        })
    }

    /// A session over `files` under `root`, which never change on disk (a
    /// Git revision's), unwatched: [`Stamps::frozen`]'s stamps, nothing
    /// read. With no files, a session over a folder that holds no project
    /// yet (ryucad's open of a folder with no manifest).
    pub fn frozen(root: &Path, files: Files) -> Fresh {
        Fresh {
            root: root.to_path_buf(),
            stamps: Stamps::frozen(root, files),
            watching: None,
            owed: Vec::new(),
            failed: false,
        }
    }

    /// The stamps become `files`' bytes, as [`Fresh::frozen`]'s, the watch
    /// and its counts kept: a session whose writes are captured rather
    /// than written (ryucad's capture sink).
    pub fn freeze(&mut self, files: Files) {
        self.stamps = Stamps::frozen(&self.root, files);
        self.owed.clear();
        self.failed = false;
    }

    /// [`Fresh::freeze`] of the files it holds with `rel`'s now `bytes`: a
    /// capture's writes taken in one at a time, not every file stamped
    /// again for each (issue #1931).
    pub fn lay(&mut self, rel: &str, bytes: Bytes) {
        self.stamps.lay(&self.root, rel, bytes);
        self.owed.clear();
        self.failed = false;
    }

    /// Gives back `changes` a check gave that the session couldn't load:
    /// the next check gives them again, so the session never answers from
    /// what it read before them as if it were up to date (#2366).
    pub fn owe(&mut self, changes: Vec<(String, &'static str)>) {
        self.owed = changes;
    }

    /// What a session `loaded` after a check gave it `changes`, which are
    /// owed when it couldn't ([`Fresh::owe`]).
    pub fn loaded<T, E>(
        &mut self,
        loaded: std::result::Result<T, E>,
        changes: &[(String, &'static str)],
    ) -> std::result::Result<T, E> {
        if loaded.is_err() {
            self.owe(changes.to_vec());
        }
        loaded
    }

    /// What a check `found`, with what is owed; a failed one is owed a
    /// full check.
    fn settled(
        &mut self,
        found: Result<Vec<(String, &'static str)>>,
    ) -> Result<Vec<(String, &'static str)>> {
        self.failed = found.is_err();
        // A failed check leaves what is owed as it is.
        let found = found?;
        Ok(joined(std::mem::take(&mut self.owed), found))
    }

    /// Checks every file, whatever events said, counting nothing: after a
    /// product had another tool write its folder (ryucad's `branch.switch`
    /// through Git) before any event came. Files gone are waited for within
    /// [`before_request`]. Returns what changed, sorted.
    pub fn check_all<T: Tracked>(&mut self) -> Result<Vec<(String, &'static str)>> {
        let found = self.waiting(Self::every::<T>);
        self.settled(found)
    }

    /// `check`, waiting for files gone if this is [`before_request`].
    fn waiting<R>(&mut self, check: impl FnOnce(&mut Self) -> R) -> R {
        self.stamps.left = match BEFORE.get() {
            true => BACK,
            false => Duration::ZERO,
        };
        let found = check(self);
        self.stamps.left = Duration::ZERO;
        found
    }

    /// Every file checked.
    fn every<T: Tracked>(&mut self) -> Result<Vec<(String, &'static str)>> {
        // Every file is read anyway: drop what this process noted.
        let _ = ryu_doc::source::take_written(std::slice::from_ref(&self.root));
        scan::<T>(&mut self.stamps, &self.root)
    }

    /// The files as last read.
    pub fn stamps(&self) -> &Stamps {
        &self.stamps
    }

    /// Watches the folder for file events, with markers in `markers`
    /// (outside the project), checking every file at least every
    /// `every`: what a daemon's session does. `<NAME>_NO_WATCH` set, or a
    /// folder that can't be watched, leaves every request checking every
    /// file, and says why.
    pub fn watch<T: Tracked>(&mut self, markers: &Path, every: Duration) {
        let var = no_watch_var(T::NAME);
        let watch = if std::env::var_os(&var).is_some() {
            Err(format!("{var} is set"))
        } else {
            Watch::start(&self.root, markers, T::keep)
        };
        self.set_watch::<T>(watch, every);
    }

    /// [`Fresh::watch`] with `watch` given, or why there is none (tests).
    pub fn set_watch<T: Tracked>(
        &mut self,
        watch: std::result::Result<Watch, String>,
        every: Duration,
    ) {
        if let Err(why) = &watch {
            eprintln!(
                "{}: watch_unavailable: can't watch {} ({why}); checking every file on every \
                 request",
                T::NAME,
                self.root.display()
            );
        }
        self.watching = Some(Watching {
            watch,
            last_full: Instant::now(),
            every,
            stats: WatchStats::default(),
            trust: EVENTS_IN_ORDER,
        });
    }

    /// Whether narrowed checks trust events alone ([`EVENTS_IN_ORDER`]
    /// by default): tests of either way on any platform.
    pub fn trust_events(&mut self, trust: bool) {
        if let Some(w) = &mut self.watching {
            w.trust = trust;
        }
    }

    /// The watch's counts for `daemon status` (`session.watch`), `None`
    /// when the session was never asked to watch.
    pub fn status(&self) -> Option<serde_json::Value> {
        let w = self.watching.as_ref()?;
        Some(w.stats.to_json(w.watch.as_ref().err().map(String::as_str)))
    }

    /// Checks the files against their stamps, reading only those whose
    /// size or time moved or whose time is too recent to trust. A watched
    /// session checks those that events named, and every file when they
    /// can't say, every `every`, or while `outside` (the session also
    /// reads files outside its folder, which the watch can't see). Any
    /// other session checks every file, as does the check after one that
    /// failed. Files gone are waited for within [`before_request`].
    /// Returns what changed, sorted.
    pub fn check<T: Tracked>(&mut self, outside: bool) -> Result<Vec<(String, &'static str)>> {
        let writes = WRITES_NEXT.with(|w| w.replace(false));
        let found = self.waiting(|f| match f.failed {
            true => f.every::<T>(),
            false => f.check_named::<T>(outside, writes),
        });
        self.settled(found)
    }

    /// [`Fresh::check`]'s, before what is owed.
    fn check_named<T: Tracked>(
        &mut self,
        outside: bool,
        writes: bool,
    ) -> Result<Vec<(String, &'static str)>> {
        let root = self.root.clone();
        let Some(Watching {
            watch: Ok(watch),
            last_full,
            every,
            stats,
            trust,
        }) = &mut self.watching
        else {
            // Every file is read anyway: drop what this process noted.
            let _ = ryu_doc::source::take_written(std::slice::from_ref(&root));
            return scan::<T>(&mut self.stamps, &root);
        };
        if outside {
            // The events are drained, but every file is checked.
            let _ = timed(watch, stats);
            return scan::<T>(&mut self.stamps, &root);
        }
        if writes && !*trust {
            // Where events can come late (macOS), a writing check checks
            // every file anyway, and that rests on the stamps' rules
            // (size, time, the racy window), not on events: so it waits
            // for no marker (ryucad 52.G, #1750; the barrier was about
            // 23 of its 24 ms). The events it didn't wait for stay queued
            // and name their paths at the next check, which only stats
            // them again; `barrier_id` doesn't move, so `late` keeps its
            // meaning. Not a narrowed check, so it counts no `missed`.
            stats.writes += 1;
            let _ = ryu_doc::source::take_written(std::slice::from_ref(&root));
            return scan::<T>(&mut self.stamps, &root);
        }
        let named = match timed(watch, stats) {
            Changes::All(why) => {
                stats.full += 1;
                stats.last_full = Some(why);
                *last_full = Instant::now();
                return scan::<T>(&mut self.stamps, &root);
            }
            Changes::Paths(p) => p,
        };
        stats.narrowed += 1;
        let mut files = Vec::new();
        let mut under = Vec::new();
        for rel in &named {
            files.extend(T::listed_at(&root, rel)?);
            under.push(path_of(&root, rel));
        }
        let listed_at = |r: &str| T::listed_at(&root, r);
        let mut changes = (self.stamps).scan_waiting(&root, files, &under, &listed_at)?;
        if last_full.elapsed() >= *every {
            // The safety net: what events missed, which a platform whose
            // events lie would show here, not as stale answers.
            *last_full = Instant::now();
            stats.full += 1;
            stats.last_full = Some("the time came to check every file");
            let missed = scan::<T>(&mut self.stamps, &root);
            let missed = match missed {
                Ok(m) => m,
                Err(e) => {
                    // The stamps hold what the narrowed check found, and
                    // what was owed before it still is.
                    self.owed = joined(std::mem::take(&mut self.owed), changes);
                    return Err(e);
                }
            };
            if !missed.is_empty() {
                if stats.missed == 0 {
                    eprintln!(
                        "{}: file events missed {} change(s) in {}, first {}; a full check \
                         found them",
                        T::NAME,
                        missed.len(),
                        root.display(),
                        missed[0].0
                    );
                }
                stats.missed += missed.len() as u64;
                changes.extend(missed);
                changes.sort();
                changes.dedup();
            }
        }
        Ok(changes)
    }

    /// Takes in the files at `written` (relative, with `/`: files or
    /// folders) that the session just wrote itself. Watched, only those
    /// are checked, and anything else that changed meanwhile is named by
    /// its events at the next [`Fresh::check`]; unwatched, or while
    /// `outside`, every file is. Counts nothing. Returns what changed,
    /// sorted (ryueda's `adopt`, moved).
    pub fn adopt<T: Tracked>(
        &mut self,
        written: &[String],
        outside: bool,
    ) -> Result<Vec<(String, &'static str)>> {
        let found = self.adopt_named::<T>(written, outside || self.failed);
        self.settled(found)
    }

    /// [`Fresh::adopt`]'s, before what is owed.
    fn adopt_named<T: Tracked>(
        &mut self,
        written: &[String],
        outside: bool,
    ) -> Result<Vec<(String, &'static str)>> {
        let watched = matches!(&self.watching, Some(Watching { watch: Ok(_), .. }));
        if outside || !watched {
            return scan::<T>(&mut self.stamps, &self.root);
        }
        let mut files = Vec::new();
        for w in written {
            files.extend(T::listed_at(&self.root, w)?);
        }
        let under: Vec<PathBuf> = written.iter().map(|w| path_of(&self.root, w)).collect();
        self.stamps.scan_under(&self.root, files, &under)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::waited;
    use super::*;
    use serde_json::json;

    /// The toy product: `m.json`, and the files of `a/` and of each
    /// folder in it.
    pub(super) struct Toy;

    impl Tracked for Toy {
        const NAME: &'static str = "toy";
        fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
            let mut out: Vec<_> = crate::fresh::read_dir(root)?
                .into_iter()
                .filter(|(p, m)| m.is_file() && p.file_name().is_some_and(|n| n == "m.json"))
                .collect();
            for (p, m) in crate::fresh::read_dir(&root.join("a"))? {
                if m.is_file() {
                    out.push((p, m));
                } else if m.is_dir() {
                    out.extend(
                        crate::fresh::read_dir(&p)?
                            .into_iter()
                            .filter(|(_, m)| m.is_file()),
                    );
                }
            }
            Ok(out)
        }
        fn tracks(rel: &str) -> bool {
            let p: Vec<&str> = rel.split('/').collect();
            matches!(p.as_slice(), ["m.json"] | ["a", _] | ["a", _, _])
        }
        fn keep(rel: &str) -> bool {
            rel == "m.json" || rel.split('/').next() == Some("a")
        }
    }

    /// The toy's files, its events all dropped: what a platform whose
    /// events lie would give.
    struct Blind;

    impl Tracked for Blind {
        const NAME: &'static str = "blind";
        fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
            Toy::listed(root)
        }
        fn tracks(rel: &str) -> bool {
            Toy::tracks(rel)
        }
        fn keep(_: &str) -> bool {
            false
        }
    }

    /// A project: `m.json`, `a/x.json`, `a/d/y.json` tracked, `b.json` not;
    /// and a markers folder beside it.
    fn project() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("p");
        fs::create_dir_all(root.join("a/d")).unwrap();
        let root = root.canonicalize().unwrap();
        fs::write(root.join("m.json"), "m").unwrap();
        fs::write(root.join("a/x.json"), "x").unwrap();
        fs::write(root.join("a/d/y.json"), "y").unwrap();
        fs::write(root.join("b.json"), "b").unwrap();
        let marks = d.path().join("m");
        (d, root, marks)
    }

    std::thread_local! {
        /// The file [`Unreadable`]'s next listing puts a folder in place of.
        static TAKEN: std::cell::RefCell<Option<PathBuf>> =
            const { std::cell::RefCell::new(None) };
    }

    /// The toy, a folder put in a file's place between a listing and its
    /// reads.
    struct Unreadable;

    impl Tracked for Unreadable {
        const NAME: &'static str = "unreadable";
        fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
            let listed = Toy::listed(root);
            if let Some(p) = TAKEN.with(|v| v.borrow_mut().take()) {
                fs::remove_file(&p).unwrap();
                fs::create_dir(p).unwrap();
            }
            listed
        }
        fn tracks(rel: &str) -> bool {
            Toy::tracks(rel)
        }
        fn keep(rel: &str) -> bool {
            Toy::keep(rel)
        }
    }

    /// A folder takes the place of `a/d/y.json` between the next listing
    /// and its reads, which fail on it. Its time is in the future, so
    /// every check reads it.
    fn taken(root: &Path) {
        let y = root.join("a/d/y.json");
        let later = std::time::SystemTime::now() + Duration::from_secs(3600);
        let f = fs::File::options().write(true).open(&y).unwrap();
        f.set_modified(later).unwrap();
        TAKEN.with(|v| *v.borrow_mut() = Some(y));
    }

    fn given(changes: Vec<(String, &'static str)>) -> Vec<String> {
        let line = |(p, how)| format!("{how} {p}");
        changes.into_iter().map(line).collect()
    }

    /// #2366: a check that fails partway loses nothing it had found.
    #[test]
    fn a_failed_check_s_changes_are_the_next_one_s() {
        let (_d, root, _) = project();
        let mut f = Fresh::open::<Unreadable>(&root).unwrap();
        fs::write(root.join("a/a.json"), "new").unwrap();
        fs::write(root.join("a/x.json"), "x, longer").unwrap();
        taken(&root);
        let before = f.stamps().digest();
        assert!(f.check::<Unreadable>(false).is_err());
        assert_eq!(f.stamps().digest(), before, "a failed scan changes nothing");
        assert_eq!(
            given(f.check::<Unreadable>(false).unwrap()),
            [
                "created a/a.json",
                "deleted a/d/y.json",
                "modified a/x.json"
            ]
        );
        assert!(f.check::<Unreadable>(false).unwrap().is_empty());
    }

    /// The same watched, where the narrowed check takes the change in and
    /// the full check after it fails.
    #[test]
    fn a_change_found_before_a_failed_full_check_is_the_next_one_s() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Unreadable>(&root).unwrap();
        f.watch::<Unreadable>(&marks, Duration::ZERO);
        f.check::<Unreadable>(false).unwrap();
        fs::write(root.join("a/x.json"), "x, longer").unwrap();
        taken(&root);
        assert!(f.check::<Unreadable>(false).is_err());
        assert_eq!(
            given(f.check::<Unreadable>(false).unwrap()),
            ["deleted a/d/y.json", "modified a/x.json"]
        );
        assert!(f.check::<Unreadable>(false).unwrap().is_empty());
    }

    /// What a session couldn't load is still owed after the full check
    /// that follows fails too.
    #[test]
    fn what_is_owed_survives_a_failed_full_check() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Unreadable>(&root).unwrap();
        f.watch::<Unreadable>(&marks, Duration::ZERO);
        f.check::<Unreadable>(false).unwrap();
        fs::write(root.join("a/x.json"), "x, longer").unwrap();
        let first = f.check::<Unreadable>(false).unwrap();
        f.owe(first);
        taken(&root);
        assert!(f.check::<Unreadable>(false).is_err());
        assert_eq!(
            given(f.check::<Unreadable>(false).unwrap()),
            ["deleted a/d/y.json", "modified a/x.json"]
        );
        assert!(f.check::<Unreadable>(false).unwrap().is_empty());
    }

    /// #2779: a file deleted and written again between two requests, as
    /// some tools save one, is waited for before a request, whether every
    /// file is checked or those events named.
    #[test]
    fn a_file_away_when_it_is_listed_is_waited_for() {
        for watched in [false, true] {
            let (_d, root, marks) = project();
            let mut f = Fresh::open::<Toy>(&root).unwrap();
            if watched {
                // A full check follows, so events that come late do no harm.
                f.watch::<Toy>(&marks, Duration::ZERO);
                f.check::<Toy>(false).unwrap();
            }
            let y = root.join("a/d/y.json");
            let mut check = || before_request(|| given(f.check::<Toy>(false).unwrap()));
            fs::remove_file(&y).unwrap();
            let saved = waited(&y, Some("saved"), &mut check);
            assert_eq!(saved, (vec!["modified a/d/y.json".to_owned()], 3));
            // Back with what it held: nothing changed.
            fs::remove_file(&y).unwrap();
            assert_eq!(waited(&y, Some("saved"), &mut check), (vec![], 3));
        }
    }

    /// #2779: files really deleted (a branch without them checked out)
    /// cost one wait together, and the next request none.
    #[test]
    fn many_deleted_files_cost_one_wait() {
        for watched in [false, true] {
            let (_d, root, marks) = project();
            let of = |i: u32| root.join(format!("a/d/{i}.json"));
            for i in 0..300 {
                fs::write(of(i), "{}").unwrap();
            }
            let mut f = Fresh::open::<Toy>(&root).unwrap();
            if watched {
                // And the full check every so often shares it too.
                f.watch::<Toy>(&marks, Duration::ZERO);
                f.check::<Toy>(false).unwrap();
            }
            for i in 0..300 {
                fs::remove_file(of(i)).unwrap();
            }
            let mut check = || before_request(|| f.check::<Toy>(false).unwrap());
            let (gone, n) = waited(&of(0), None, &mut check);
            assert_eq!((gone.len(), n), (300, 10));
            assert!(gone.iter().all(|(_, how)| *how == "deleted"));
            assert_eq!(waited(&of(0), None, &mut check), (vec![], 0));
        }
    }

    /// #2779: a session taking in its own writes, and one whose folder Git
    /// just wrote for it, wait for nothing they deleted.
    #[test]
    fn a_session_s_own_deletes_are_not_waited_for() {
        let (_d, root, _) = project();
        let y = root.join("a/d/y.json");
        let gone = (vec!["deleted a/d/y.json".to_owned()], 0);
        type How = fn(&mut Fresh) -> Result<Vec<(String, &'static str)>>;
        let ways: [How; 3] = [
            |f| f.adopt::<Toy>(&["a/d/y.json".to_owned()], false),
            |f| f.check::<Toy>(false),
            |f| f.check_all::<Toy>(),
        ];
        for way in ways {
            fs::write(&y, "y").unwrap();
            let mut f = Fresh::open::<Toy>(&root).unwrap();
            fs::remove_file(&y).unwrap();
            assert_eq!(waited(&y, None, || given(way(&mut f).unwrap())), gone);
            let next = || before_request(|| given(f.check::<Toy>(false).unwrap()));
            assert_eq!(waited(&y, None, next), (vec![], 0));
        }
    }

    /// A folder in a file's place isn't the file back: it is deleted at
    /// once.
    #[test]
    fn a_folder_in_a_file_s_place_is_not_waited_for() {
        let (_d, root, _) = project();
        let mut f = Fresh::open::<Toy>(&root).unwrap();
        let y = root.join("a/d/y.json");
        fs::remove_file(&y).unwrap();
        fs::create_dir(&y).unwrap();
        let check = || before_request(|| given(f.check::<Toy>(false).unwrap()));
        let gone = vec!["deleted a/d/y.json".to_owned()];
        assert_eq!(waited(&y, None, check), (gone, 0));
    }

    /// What a session couldn't load is given again, as it differs from
    /// what the session last loaded.
    #[test]
    fn owed_changes_join_the_next_check_s() {
        let (_d, root, _) = project();
        let mut f = Fresh::open::<Toy>(&root).unwrap();
        fs::write(root.join("a/n.json"), "n").unwrap();
        fs::remove_file(root.join("a/x.json")).unwrap();
        let first = f.check::<Toy>(false).unwrap();
        assert_eq!(
            given(first.clone()),
            ["created a/n.json", "deleted a/x.json"]
        );
        f.owe(first);
        fs::write(root.join("a/n.json"), "n, longer").unwrap();
        fs::write(root.join("a/x.json"), "x, back").unwrap();
        let next = f.check::<Toy>(false).unwrap();
        assert_eq!(given(next), ["created a/n.json", "modified a/x.json"]);
        assert!(f.check::<Toy>(false).unwrap().is_empty());
    }

    fn rels(root: &Path, files: Vec<(PathBuf, fs::Metadata)>) -> Vec<String> {
        let mut v: Vec<String> = files.into_iter().map(|(p, _)| relative(root, &p)).collect();
        v.sort();
        v
    }

    #[test]
    fn listed_at_gives_the_tracked_files_at_or_under_a_path() {
        let (_d, root, _) = project();
        let at = |rel| rels(&root, Toy::listed_at(&root, rel).unwrap());
        assert_eq!(at("a"), ["a/d/y.json", "a/x.json"]);
        assert_eq!(at("a/d"), ["a/d/y.json"]);
        assert_eq!(at("a/x.json"), ["a/x.json"]);
        assert_eq!(at("m.json"), ["m.json"]);
        assert!(at("b.json").is_empty());
        assert!(at("a/gone").is_empty());
    }

    #[test]
    fn the_variable_is_named_for_the_product() {
        assert_eq!(no_watch_var("ryuplm"), "RYUPLM_NO_WATCH");
        assert_eq!(no_watch_var("ryucad"), "RYUCAD_NO_WATCH");
    }

    #[test]
    fn the_toy_agrees_with_itself() {
        let (_d, root, _) = project();
        assert_eq!(disagreements::<Toy>(&root).unwrap(), Vec::<String>::new());
    }

    /// A link the listing follows and `listed_at` doesn't is named: the
    /// toy's listing follows links (`read_dir`), the default walk doesn't.
    #[cfg(unix)]
    #[test]
    fn a_linked_file_listed_but_not_given_by_listed_at_is_named() {
        let (d, root, _) = project();
        fs::remove_file(root.join("m.json")).unwrap();
        fs::write(d.path().join("elsewhere.json"), "m").unwrap();
        std::os::unix::fs::symlink(d.path().join("elsewhere.json"), root.join("m.json")).unwrap();
        let got = disagreements::<Toy>(&root).unwrap();
        assert!(
            got.contains(&"listed_at(m.json) gives []".to_owned()),
            "{got:?}"
        );
    }

    /// The toy, its `m.json` read through a link as its listing reads it
    /// (Unix only: the test that uses it makes a symlink).
    #[cfg(unix)]
    struct Linked;

    #[cfg(unix)]
    impl Tracked for Linked {
        const NAME: &'static str = "linked";
        const ROOT_FILES: &'static [&'static str] = &["m.json"];
        fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
            Toy::listed(root)
        }
        fn tracks(rel: &str) -> bool {
            Toy::tracks(rel)
        }
        fn keep(rel: &str) -> bool {
            Toy::keep(rel)
        }
    }

    /// A root file named in `ROOT_FILES` is given through its link, so the
    /// listing and `listed_at` agree (#1177's review, for every product).
    #[cfg(unix)]
    #[test]
    fn a_root_file_is_read_through_its_link() {
        let (d, root, _) = project();
        fs::remove_file(root.join("m.json")).unwrap();
        fs::write(d.path().join("elsewhere.json"), "m").unwrap();
        std::os::unix::fs::symlink(d.path().join("elsewhere.json"), root.join("m.json")).unwrap();
        assert_eq!(
            disagreements::<Linked>(&root).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            rels(&root, Linked::listed_at(&root, "m.json").unwrap()),
            ["m.json"]
        );
        // Gone, or a folder: nothing.
        fs::remove_file(root.join("m.json")).unwrap();
        assert!(Linked::listed_at(&root, "m.json").unwrap().is_empty());
        fs::create_dir(root.join("m.json")).unwrap();
        assert!(Linked::listed_at(&root, "m.json").unwrap().is_empty());
    }

    #[test]
    fn a_listing_that_disagrees_is_named() {
        let (_d, root, _) = project();
        /// Takes `a/x.json` out of `tracks` but not out of `listed`.
        struct Wrong;
        impl Tracked for Wrong {
            const NAME: &'static str = "wrong";
            fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
                Toy::listed(root)
            }
            fn tracks(rel: &str) -> bool {
                Toy::tracks(rel) && rel != "a/x.json"
            }
            fn keep(rel: &str) -> bool {
                Toy::keep(rel)
            }
        }
        let got = disagreements::<Wrong>(&root).unwrap();
        assert!(
            got.contains(&"listed, not tracked: a/x.json".to_owned()),
            "{got:?}"
        );
        // Events under `a/` dropped: named on the way to the file.
        assert!(
            disagreements::<Blind>(&root)
                .unwrap()
                .contains(&"events dropped at a (on the way to a/d/y.json)".to_owned())
        );
    }

    #[test]
    fn an_unwatched_session_checks_every_file() {
        let (_d, root, _) = project();
        let mut f = Fresh::open::<Toy>(&root).unwrap();
        assert!(f.status().is_none());
        assert_eq!(f.stamps().snapshot().len(), 3);
        fs::write(root.join("a/x.json"), "xx").unwrap();
        assert_eq!(
            f.check::<Toy>(false).unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
    }

    #[test]
    fn a_watch_that_cant_start_checks_every_file_and_says_why() {
        let (_d, root, _) = project();
        let mut f = Fresh::open::<Toy>(&root).unwrap();
        f.set_watch::<Toy>(Err("off for the test".into()), crate::fresh::RESCAN);
        fs::write(root.join("m.json"), "mm").unwrap();
        assert_eq!(
            f.check::<Toy>(false).unwrap(),
            [("m.json".to_owned(), "modified")]
        );
        let s = f.status().unwrap();
        assert_eq!(s["watching"], json!(false), "{s}");
        assert_eq!(s["unavailable"], json!("off for the test"), "{s}");
        assert_eq!(s["code"], json!("watch_unavailable"), "{s}");
    }

    #[test]
    fn a_watched_session_checks_what_events_name() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Toy>(&root).unwrap();
        f.watch::<Toy>(&marks, std::time::Duration::from_secs(3600));
        f.trust_events(true);
        // The watch started: every file, once.
        assert!(f.check::<Toy>(false).unwrap().is_empty());
        fs::write(root.join("a/x.json"), "xx").unwrap();
        fs::write(root.join("b.json"), "bb").unwrap(); // not tracked
        assert_eq!(
            f.check::<Toy>(false).unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
        // A folder renamed: checked under both names.
        fs::rename(root.join("a/d"), root.join("a/e")).unwrap();
        assert_eq!(
            f.check::<Toy>(false).unwrap(),
            [
                ("a/d/y.json".to_owned(), "deleted"),
                ("a/e/y.json".to_owned(), "created")
            ]
        );
        assert!(f.check::<Toy>(false).unwrap().is_empty());
        let s = f.status().unwrap();
        assert_eq!(s["watching"], json!(true), "{s}");
        assert_eq!(s["full_checks"], json!(1), "{s}");
        assert_eq!(s["narrowed_checks"], json!(3), "{s}");
        assert_eq!(s["missed"], json!(0), "{s}");
        assert_eq!(s["last_full"], json!("the watch started"), "{s}");
        assert_eq!(s["late"], json!(0), "{s}");
        let (sum, max) = (
            s["barrier_ms"].as_f64().unwrap(),
            s["barrier_max_ms"].as_f64().unwrap(),
        );
        assert!(max > 0.0 && max <= sum, "{s}");
    }

    #[test]
    fn what_events_miss_the_rescan_finds_and_counts() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Blind>(&root).unwrap();
        f.watch::<Blind>(&marks, std::time::Duration::ZERO);
        assert!(f.check::<Blind>(false).unwrap().is_empty());
        fs::write(root.join("a/x.json"), "xx").unwrap();
        assert_eq!(
            f.check::<Blind>(false).unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
        let s = f.status().unwrap();
        assert_eq!(s["missed"], json!(1), "{s}");
        assert_eq!(
            s["last_full"],
            json!("the time came to check every file"),
            "{s}"
        );
    }

    /// #1373: where events may come after the request's marker (macOS),
    /// a check for a request that writes checks every file, with no
    /// barrier (ryucad 52.G): counted as a writing check, neither full nor
    /// narrowed, and it counts no misses. A read's check stays narrowed.
    #[test]
    fn where_events_come_late_a_writing_check_checks_every_file() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Blind>(&root).unwrap();
        f.watch::<Blind>(&marks, std::time::Duration::from_secs(3600));
        f.trust_events(false);
        assert!(f.check::<Blind>(false).unwrap().is_empty());
        fs::write(root.join("a/x.json"), "xx").unwrap();
        // A read: narrowed, so the write events dropped isn't seen yet.
        assert!(f.check::<Blind>(false).unwrap().is_empty());
        let barriers = f.status().unwrap()["barriers"].clone();
        // A write: every file, and no barrier.
        super::next_check_writes();
        assert_eq!(
            f.check::<Blind>(false).unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
        assert_eq!(f.status().unwrap()["barriers"], barriers);
        // Taken: the next check is a read's again.
        fs::write(root.join("a/x.json"), "xxx").unwrap();
        assert!(f.check::<Blind>(false).unwrap().is_empty());
        let s = f.status().unwrap();
        assert_eq!(s["watching"], json!(true), "{s}");
        assert_eq!(s["full_checks"], json!(1), "{s}");
        assert_eq!(s["narrowed_checks"], json!(2), "{s}");
        assert_eq!(s["write_checks"], json!(1), "{s}");
        assert_eq!(s["barriers"], json!(3), "{s}");
        assert_eq!(s["missed"], json!(0), "{s}");
        assert_eq!(s["last_full"], json!("the watch started"), "{s}");
        assert_eq!(super::EVENTS_IN_ORDER, !cfg!(target_os = "macos"));
    }

    /// ryucad 52.G (#1750): a writing check where events can come late
    /// makes no marker. The events it didn't wait for name their path at
    /// the next check, which finds the file's stamp already holds it and
    /// reads nothing.
    #[test]
    fn a_writing_check_where_events_come_late_waits_for_no_marker() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Toy>(&root).unwrap();
        f.watch::<Toy>(&marks, std::time::Duration::from_secs(3600));
        f.trust_events(false);
        assert!(f.check::<Toy>(false).unwrap().is_empty());
        let made = |m: &Path| fs::read_dir(m).map(|d| d.count()).unwrap_or(0);
        let (barriers, markers) = (f.status().unwrap()["barriers"].clone(), made(&marks));
        fs::write(root.join("a/x.json"), "xx").unwrap();
        super::next_check_writes();
        assert_eq!(
            f.check::<Toy>(false).unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
        assert_eq!(f.status().unwrap()["barriers"], barriers);
        assert_eq!(made(&marks), markers);
        // The write's events, queued, name it at the next check: stated
        // again and found unchanged (read once more at most: the writing
        // check's scan came within the racy window of its time).
        assert!(f.check::<Toy>(false).unwrap().is_empty());
        assert!(f.stamps().last_reads() <= 1);
        assert_eq!(f.status().unwrap()["write_checks"], json!(1));
    }

    /// Where events are trusted (Linux, Windows), a writing check is a
    /// narrowed one behind the barrier, as before ryucad 52.G.
    #[test]
    fn a_writing_check_where_events_are_trusted_still_barriers() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Toy>(&root).unwrap();
        f.watch::<Toy>(&marks, std::time::Duration::from_secs(3600));
        f.trust_events(true);
        assert!(f.check::<Toy>(false).unwrap().is_empty());
        let barriers = f.status().unwrap()["barriers"].as_u64().unwrap();
        fs::write(root.join("a/x.json"), "xx").unwrap();
        super::next_check_writes();
        assert_eq!(
            f.check::<Toy>(false).unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
        let s = f.status().unwrap();
        assert_eq!(s["barriers"], json!(barriers + 1), "{s}");
        assert_eq!(s["write_checks"], json!(0), "{s}");
        // The first check after the watch started was a full one.
        assert_eq!(s["narrowed_checks"], json!(1), "{s}");
    }

    #[test]
    fn a_frozen_session_holds_its_files_and_reads_none() {
        use std::sync::Arc;
        let (_d, root, _) = project();
        let then: crate::fresh::Files = [("a/x.json".to_owned(), Arc::<[u8]>::from(&b"then"[..]))]
            .into_iter()
            .collect();
        let mut f = Fresh::frozen(&root, then.clone());
        assert_eq!(*f.stamps().snapshot(), then);
        assert_eq!(
            f.stamps().bytes(&root.join("a").join("x.json")),
            Some(&b"then"[..])
        );
        assert!(f.status().is_none());
        // Frozen again over other bytes: the bytes replaced, the watch kept.
        f.set_watch::<Toy>(Err("off for the test".into()), crate::fresh::RESCAN);
        let now: crate::fresh::Files = [("m.json".to_owned(), Arc::<[u8]>::from(&b"now"[..]))]
            .into_iter()
            .collect();
        f.freeze(now.clone());
        assert_eq!(*f.stamps().snapshot(), now);
        assert_eq!(
            f.status().unwrap()["unavailable"],
            json!("off for the test")
        );
    }

    #[test]
    fn check_all_checks_every_file_whatever_events_said() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Blind>(&root).unwrap();
        f.watch::<Blind>(&marks, std::time::Duration::from_secs(3600));
        f.trust_events(true);
        assert!(f.check::<Blind>(false).unwrap().is_empty());
        fs::write(root.join("a/x.json"), "xx").unwrap();
        // Blind's events are all dropped: a narrowed check misses the
        // write, a forced full one doesn't.
        assert!(f.check::<Blind>(false).unwrap().is_empty());
        assert_eq!(
            f.check_all::<Blind>().unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
        // Counted as neither: only the watch's own checks are.
        let s = f.status().unwrap();
        assert_eq!(s["full_checks"], json!(1), "{s}");
        assert_eq!(s["narrowed_checks"], json!(1), "{s}");
    }

    #[test]
    fn adopt_checks_only_what_was_written_when_watched() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Toy>(&root).unwrap();
        f.watch::<Toy>(&marks, std::time::Duration::from_secs(3600));
        f.trust_events(true);
        assert!(f.check::<Toy>(false).unwrap().is_empty());
        fs::write(root.join("a/x.json"), "xx").unwrap();
        fs::write(root.join("m.json"), "mm").unwrap();
        assert_eq!(
            f.adopt::<Toy>(&["a/x.json".to_owned()], false).unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
        // The other write is the next check's, named by its event.
        assert_eq!(
            f.check::<Toy>(false).unwrap(),
            [("m.json".to_owned(), "modified")]
        );
        // A folder written: the files under it.
        fs::write(root.join("a/d/z.json"), "z").unwrap();
        assert_eq!(
            f.adopt::<Toy>(&["a/d".to_owned()], false).unwrap(),
            [("a/d/z.json".to_owned(), "created")]
        );
        // While outside: every file.
        fs::write(root.join("a/d/y.json"), "yy").unwrap();
        assert_eq!(
            f.adopt::<Toy>(&[], true).unwrap(),
            [("a/d/y.json".to_owned(), "modified")]
        );
        let s = f.status().unwrap();
        assert_eq!(s["full_checks"], json!(1), "{s}");
        assert_eq!(s["narrowed_checks"], json!(1), "{s}");
        // Unwatched: every file.
        let mut g = Fresh::open::<Toy>(&root).unwrap();
        fs::write(root.join("a/x.json"), "xxx").unwrap();
        assert_eq!(
            g.adopt::<Toy>(&[], false).unwrap(),
            [("a/x.json".to_owned(), "modified")]
        );
    }

    #[test]
    fn a_session_reading_outside_its_folder_checks_every_file() {
        let (_d, root, marks) = project();
        let mut f = Fresh::open::<Blind>(&root).unwrap();
        f.watch::<Blind>(&marks, std::time::Duration::from_secs(3600));
        assert!(f.check::<Blind>(true).unwrap().is_empty());
        fs::write(root.join("a/d/y.json"), "yy").unwrap();
        assert_eq!(
            f.check::<Blind>(true).unwrap(),
            [("a/d/y.json".to_owned(), "modified")]
        );
        assert_eq!(f.status().unwrap()["narrowed_checks"], json!(0));
    }
}
