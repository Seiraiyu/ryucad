//! Footprint models' meshes for the 3D board (ryueda 19.F, design 1361):
//! kept on disk under ryueda's cache folder, and made by a pool of
//! meshers off the request thread.
//!
//! [`Cache`] is `meshes/v2/<key>.mesh` (`ryucad.mesh.1` bytes) and
//! `<key>.looks.json` (the colours), written atomically, kept to
//! [`MAX_BYTES`] by dropping the least recently used (a read touches its
//! entry). An entry that doesn't decode is a miss, removed.
//!
//! [`Models`] is a session's: what each model's mesh is ([`MeshState`]),
//! a queue of models to mesh, and at most [`WORKERS`] threads each
//! running [`crate::mesher::mesh`]. A model is meshed once a session,
//! however many boards ask; each one finished is kept for the daemon to
//! tell (`model3d.meshed`) at its next settle. One that fails in a way that
//! may pass is tried again after each of [`WAITS`], `Pending` meanwhile;
//! one ryucad refuses isn't, until ryucad changes (#2589).

use super::model3d::{MeshState, Wanted};
use crate::error::{Error, Result};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The cache's folder below ryueda's cache folder.
pub const LAYOUT: &str = "meshes/v2";
/// The folder before it, never read: until #2589 two meshers could share a
/// scratch file, so it may hold one model's mesh under another's key.
const OLD_LAYOUT: &str = "meshes/v1";
/// How long a mesh in the older folder goes unused before it is removed.
/// An older ryueda still running takes a mesh it once saw for kept, and
/// shows a placeholder where it has gone; each use touches it.
const OLD_UNUSED: Duration = Duration::from_secs(30 * 24 * 3600);
/// The most the cache holds before it drops the least recently used.
pub const MAX_BYTES: u64 = 1 << 30;
/// Meshers at most at once.
pub const WORKERS: usize = 4;
/// How long a model waits for each further try after a failure that may
/// pass ([`crate::mesher::may_pass`]); after the last it is `Failed`.
pub const WAITS: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_secs(2),
    Duration::from_secs(8),
];
/// The longest a mesher sleeps before it looks for models again.
const NAP: Duration = Duration::from_millis(250);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Meshes on disk.
#[derive(Clone, Debug)]
pub struct Cache {
    dir: PathBuf,
    max: u64,
    /// An older layout's folder, swept when this one is written.
    old: Option<PathBuf>,
}

impl Cache {
    /// The cache in `dir`, kept to `max` bytes.
    pub fn at(dir: PathBuf, max: u64) -> Cache {
        Cache {
            dir,
            max,
            old: None,
        }
    }

    /// The user's: under ryueda's cache folder, else this process's own
    /// folder under the system's temporary one.
    pub fn for_user() -> Cache {
        crate::parts::cache_root().map_or_else(
            |_| {
                let own = format!("ryueda-meshes-{}", std::process::id());
                Cache::at(std::env::temp_dir().join(own), MAX_BYTES)
            },
            |r| Cache::under(&r),
        )
    }

    /// The one kept in `root`, ryueda's cache folder: [`LAYOUT`].
    fn under(root: &Path) -> Cache {
        Cache {
            old: Some(root.join(OLD_LAYOUT)),
            ..Cache::at(root.join(LAYOUT), MAX_BYTES)
        }
    }

    /// Where `key`'s mesh is (or would be).
    pub fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.mesh"))
    }

    fn looks_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.looks.json"))
    }

    /// Whether `key` is kept, without reading it.
    pub fn has(&self, key: &str) -> bool {
        self.path(key).is_file() && self.looks_path(key).is_file()
    }

    /// `key`'s mesh and colours, touched as used; `None` for a miss, and
    /// an entry that doesn't read is removed.
    pub fn get(&self, key: &str) -> Option<(Vec<u8>, Value)> {
        let (path, looks) = (self.path(key), self.looks_path(key));
        let read = || -> Option<(Vec<u8>, Value)> {
            let bytes = std::fs::read(&path).ok()?;
            ryu_mcad::mesh::decode(&bytes).ok()?;
            let looks = serde_json::from_slice(&std::fs::read(&looks).ok()?).ok()?;
            Some((bytes, looks))
        };
        match read() {
            Some(v) => {
                let now = std::time::SystemTime::now();
                if let Ok(f) = std::fs::File::options().append(true).open(&path) {
                    let _ = f.set_modified(now);
                }
                Some(v)
            }
            None => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_file(&looks);
                None
            }
        }
    }

    /// Keeps `key`'s mesh and colours, then trims the cache.
    pub fn put(&self, key: &str, bytes: &[u8], looks: &Value) -> Result<()> {
        std::fs::create_dir_all(&self.dir).map_err(|e| Error::io(&self.dir, &e))?;
        crate::source::write_atomic(&self.looks_path(key), looks.to_string().as_bytes())?;
        crate::source::write_atomic(&self.path(key), bytes)?;
        if let Some(old) = &self.old {
            sweep(old, OLD_UNUSED);
        }
        self.trim();
        Ok(())
    }

    /// Drops the least recently used meshes until the rest fit.
    fn trim(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut all: Vec<(std::time::SystemTime, u64, String)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let key = name.strip_suffix(".mesh")?.to_owned();
                let m = e.metadata().ok()?;
                let looks = std::fs::metadata(self.looks_path(&key)).map_or(0, |l| l.len());
                Some((m.modified().ok()?, m.len() + looks, key))
            })
            .collect();
        let mut total: u64 = all.iter().map(|a| a.1).sum();
        all.sort();
        for (_, n, key) in all {
            if total <= self.max {
                break;
            }
            let _ = std::fs::remove_file(self.path(&key));
            let _ = std::fs::remove_file(self.looks_path(&key));
            total -= n;
        }
    }
}

/// Removes the meshes in `dir` that nothing used for `unused`, and `dir`
/// once it is empty. Only a cache's own files, and only in a folder: where
/// `dir` is a link, what it leads to is left alone.
fn sweep(dir: &Path, unused: Duration) {
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let old = |p: &Path| {
        std::fs::symlink_metadata(p)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .and_then(|m| m.modified().ok()?.elapsed().ok())
            .is_some_and(|t| t >= unused)
    };
    // Every file is judged before any goes: a folder may list a mesh
    // before its colours, which would then be judged by their own date.
    let mut gone = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let mesh = match (name.strip_suffix(".mesh"), name.strip_suffix(".looks.json")) {
            (Some(_), _) => e.path(),
            // The colours go with their mesh, whose use alone is touched.
            (None, Some(key)) => {
                let mesh = dir.join(format!("{key}.mesh"));
                if mesh.exists() { mesh } else { e.path() }
            }
            (None, None) => continue,
        };
        if old(&mesh) {
            gone.push(e.path());
        }
    }
    for p in gone {
        let _ = std::fs::remove_file(p);
    }
    let _ = std::fs::remove_dir(dir);
}

/// Which program a path holds: another once ryucad is upgraded.
type Stamp = (PathBuf, u64, Option<std::time::SystemTime>);

fn stamp(exe: Option<&PathBuf>) -> Option<Stamp> {
    let exe = exe?;
    let m = std::fs::metadata(exe).ok();
    Some((
        exe.clone(),
        m.as_ref().map_or(0, std::fs::Metadata::len),
        m.and_then(|m| m.modified().ok()),
    ))
}

/// What a session's models are.
struct Inner {
    cache: Cache,
    exe: Option<PathBuf>,
    /// `exe` is looked for again when a board is asked.
    find: bool,
    /// The program `exe` was when last looked at.
    stamp: Option<Stamp>,
    /// Why `exe` can mesh no model: it is too old (#2153).
    too_old: Option<Value>,
    /// Meshes made or failed this session, and those queued or meshing.
    states: BTreeMap<String, MeshState>,
    queue: VecDeque<Wanted>,
    /// Models to try again, each when, and the tries each has had.
    later: Vec<(Instant, Wanted)>,
    tries: BTreeMap<String, usize>,
    /// The meshers running, the one waiting for `later` with them.
    busy: usize,
    waiting: bool,
    /// Finished since last told: each key and its `ok` or `error`.
    told: Vec<Value>,
}

/// A session's models: their states, their meshers and what to tell.
#[derive(Clone)]
pub struct Models {
    inner: Arc<Mutex<Inner>>,
    /// Where meshers write before the cache takes the bytes.
    scratch: PathBuf,
    /// The wait before each further try.
    waits: Vec<Duration>,
    /// How long one run may take: [`crate::mesher::CAP`].
    cap: Duration,
}

impl std::fmt::Debug for Models {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Models")
    }
}

impl Models {
    /// Models kept in `cache`, meshed by `exe` (none: every model is
    /// `no_mesher`).
    pub fn new(cache: Cache, exe: Option<PathBuf>) -> Models {
        let scratch = std::env::temp_dir();
        Models {
            inner: Arc::new(Mutex::new(Inner {
                cache,
                stamp: stamp(exe.as_ref()),
                exe,
                find: false,
                too_old: None,
                states: BTreeMap::new(),
                queue: VecDeque::new(),
                later: Vec::new(),
                tries: BTreeMap::new(),
                busy: 0,
                waiting: false,
                told: Vec::new(),
            })),
            scratch,
            waits: WAITS.to_vec(),
            cap: crate::mesher::CAP,
        }
    }

    /// The same models, each run held to `cap` instead.
    #[cfg(all(test, unix))]
    fn held_to(mut self, cap: Duration) -> Models {
        self.cap = cap;
        self
    }

    /// The same models tried again after each of `waits` instead.
    #[cfg(all(test, unix))]
    fn trying_after(mut self, waits: &[Duration]) -> Models {
        self.waits = waits.to_vec();
        self
    }

    /// The user's cache and the ryucad [`crate::mesher::find`] finds.
    pub fn for_user() -> Models {
        let m = Models::new(Cache::for_user(), crate::mesher::find());
        lock(&m.inner).find = true;
        m
    }

    /// Looks at ryucad again: installed or upgraded since, the models it
    /// couldn't mesh are meshed when next asked.
    pub fn refresh(&self) {
        let mut i = lock(&self.inner);
        if i.find {
            i.exe = crate::mesher::find();
        }
        let now = stamp(i.exe.as_ref());
        if i.stamp != now {
            i.stamp = now;
            i.too_old = None;
            i.tries.clear();
            i.states.retain(|_, s| !matches!(s, MeshState::Failed(_)));
        }
    }

    /// Whether there is a ryucad to mesh with.
    pub fn installed(&self) -> bool {
        lock(&self.inner).exe.is_some()
    }

    /// What `w`'s mesh is now: kept on disk is `cached`, one not yet
    /// asked for `pending` (queue it with [`Models::queue`]).
    pub fn state(&self, w: &Wanted) -> MeshState {
        let mut i = lock(&self.inner);
        match i.states.get(&w.key) {
            // Queued or being meshed when ryucad was removed, or when
            // another model found it too old: it ends without being told
            // (#2850), so it is what one never asked for is.
            Some(MeshState::Pending) if i.exe.is_none() || i.too_old.is_some() => {}
            Some(s) => return s.clone(),
            None => {}
        }
        if i.cache.has(&w.key) {
            i.states.insert(w.key.clone(), MeshState::Cached);
            return MeshState::Cached;
        }
        if i.exe.is_none() {
            return MeshState::NoMesher;
        }
        if let Some(e) = &i.too_old {
            return MeshState::MesherTooOld(e.clone());
        }
        MeshState::Pending
    }

    /// Queues every model of `wanted` neither kept nor asked for yet, and
    /// starts meshers for them, at most [`WORKERS`] at once.
    pub fn queue(&self, wanted: &[Wanted]) {
        let start = {
            let mut i = lock(&self.inner);
            if i.exe.is_none() || i.too_old.is_some() {
                return;
            }
            let mut seen = BTreeSet::new();
            for w in wanted {
                if i.states.contains_key(&w.key) || i.cache.has(&w.key) || !seen.insert(&w.key) {
                    continue;
                }
                i.states.insert(w.key.clone(), MeshState::Pending);
                i.queue.push_back(w.clone());
            }
            let n = WORKERS.saturating_sub(i.busy).min(i.queue.len());
            i.busy += n;
            n
        };
        for _ in 0..start {
            let me = self.clone();
            let run = std::thread::Builder::new().spawn(move || me.work());
            if run.is_err() {
                // No thread to be had: the models stay queued, and the
                // next ask starts meshers for them.
                lock(&self.inner).busy -= 1;
            }
        }
    }

    /// The next model to mesh, those due again before the rest; `None`
    /// when there is nothing for this mesher. One mesher alone waits for
    /// models to be due, so the others end.
    fn next(&self) -> Option<Wanted> {
        let mut waits = false;
        loop {
            let nap = {
                let mut i = lock(&self.inner);
                if waits {
                    i.waiting = false;
                }
                let now = Instant::now();
                if let Some(n) = i.later.iter().position(|l| l.0 <= now) {
                    return Some(i.later.swap_remove(n).1);
                }
                if let Some(w) = i.queue.pop_front() {
                    return Some(w);
                }
                let first = i.later.iter().map(|l| l.0).min();
                match first {
                    Some(at) if !i.waiting => {
                        i.waiting = true;
                        waits = true;
                        at.saturating_duration_since(now).min(NAP)
                    }
                    _ => {
                        i.busy -= 1;
                        return None;
                    }
                }
            };
            std::thread::sleep(nap);
        }
    }

    /// A mesher's loop: takes models until none is left.
    fn work(&self) {
        while let Some(w) = self.next() {
            let (exe, cache, stamp) = {
                let mut i = lock(&self.inner);
                if i.exe.is_none() {
                    // ryucad was removed since: asked for again once there
                    // is one.
                    i.states.remove(&w.key);
                }
                (i.exe.clone(), i.cache.clone(), i.stamp.clone())
            };
            let Some(exe) = exe else { continue };
            let made = if cache.has(&w.key) {
                // Another daemon's, since it was queued.
                Ok(())
            } else {
                crate::mesher::mesh(&exe, &w.source, &self.scratch, self.cap)
                    .and_then(|m| cache.put(&w.key, &m.bytes, &m.looks))
            };
            let mut i = lock(&self.inner);
            match made {
                Ok(()) => {
                    i.tries.remove(&w.key);
                    i.states.insert(w.key.clone(), MeshState::Cached);
                    i.told.push(json!({"key": w.key, "ok": true}));
                }
                // Another ryucad since: meshed again when next asked.
                Err(e) if i.stamp != stamp => {
                    i.states.remove(&w.key);
                    i.told.push(json!({"key": w.key, "ok": false, "error": e}));
                }
                // No model will do: the queue is dropped, and one told.
                Err(e) if crate::mesher::is_too_old(&e) => {
                    let e = json!(e);
                    i.states.remove(&w.key);
                    for q in std::mem::take(&mut i.queue) {
                        i.states.remove(&q.key);
                    }
                    for (_, q) in std::mem::take(&mut i.later) {
                        i.states.remove(&q.key);
                    }
                    if i.too_old.is_none() {
                        i.told.push(json!({"key": w.key, "ok": false, "error": e}));
                        i.too_old = Some(e);
                    }
                }
                Err(e) => {
                    let tries = i.tries.entry(w.key.clone()).or_default();
                    *tries += 1;
                    let tries = *tries;
                    if crate::mesher::may_pass(&e)
                        && let Some(wait) = self.waits.get(tries - 1)
                    {
                        i.later.push((Instant::now() + *wait, w));
                        continue;
                    }
                    i.tries.remove(&w.key);
                    let e = json!(if tries > 1 { e.with("tries", tries) } else { e });
                    i.states.insert(w.key.clone(), MeshState::Failed(e.clone()));
                    i.told.push(json!({"key": w.key, "ok": false, "error": e}));
                }
            }
        }
    }

    /// The meshes finished since last asked, each `{key, ok, error?}`.
    pub fn take_told(&self) -> Vec<Value> {
        std::mem::take(&mut lock(&self.inner).told)
    }

    /// Where `key`'s mesh is kept.
    pub fn path(&self, key: &str) -> PathBuf {
        lock(&self.inner).cache.path(key)
    }

    /// `key`'s mesh and colours when kept; its state otherwise.
    pub fn get(&self, key: &str) -> std::result::Result<(Vec<u8>, Value), Option<MeshState>> {
        let mut i = lock(&self.inner);
        if let Some(v) = i.cache.get(key) {
            return Ok(v);
        }
        if i.exe.is_none() && !i.states.contains_key(key) {
            return Err(Some(MeshState::NoMesher));
        }
        if let Some(e) = &i.too_old {
            return Err(Some(MeshState::MesherTooOld(e.clone())));
        }
        if i.states.get(key) == Some(&MeshState::Cached) {
            // Dropped from the disk since: meshed again when next asked.
            i.states.remove(key);
            return Err(None);
        }
        Err(i.states.get(key).cloned())
    }

    /// The longest `n` models can take, every try of each run to its cap.
    pub fn longest(&self, n: usize) -> Duration {
        let n = u32::try_from(n).unwrap_or(u32::MAX).max(1);
        let tries = u32::try_from(self.waits.len() + 1).unwrap_or(u32::MAX);
        self.cap
            .saturating_mul(tries)
            .saturating_add(self.waits.iter().sum())
            .saturating_mul(n)
    }

    /// Waits until nothing is queued, meshing or to be tried again, at most `limit`;
    /// whether it got there.
    pub fn wait(&self, limit: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < limit {
            {
                let i = lock(&self.inner);
                if i.busy == 0 && i.queue.is_empty() && i.later.is_empty() {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesher::Source;

    fn mesh_bytes() -> Vec<u8> {
        ryu_mcad::mesh::encode(&[], false)
    }

    #[test]
    fn a_kept_mesh_reads_back_and_a_corrupt_one_is_a_miss_removed() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::at(dir.path().to_path_buf(), MAX_BYTES);
        assert!(c.get("k").is_none());
        c.put("k", &mesh_bytes(), &json!([{"colour": "#ff0000"}]))
            .unwrap();
        assert!(c.has("k"));
        assert_eq!(
            c.get("k").unwrap(),
            (mesh_bytes(), json!([{"colour": "#ff0000"}]))
        );
        std::fs::write(c.path("k"), b"RYMS junk").unwrap();
        assert!(c.get("k").is_none());
        assert!(!c.path("k").exists() && !c.has("k"));
    }

    fn aged(path: &Path, by: Duration) {
        std::fs::File::options()
            .append(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - by)
            .unwrap();
    }

    /// #2589: an older ryueda may have kept one model's mesh under
    /// another's key, so none it kept is read.
    #[test]
    fn meshes_an_older_ryueda_kept_are_never_read_and_go_once_unused() {
        let root = tempfile::tempdir().unwrap();
        let v1 = root.path().join("meshes/v1");
        let old = Cache::at(v1.clone(), MAX_BYTES);
        for k in ["used", "unused"] {
            old.put(k, &mesh_bytes(), &json!([])).unwrap();
        }
        // Both colours' files are old: a use touches the mesh alone.
        for p in [
            old.path("unused"),
            old.looks_path("unused"),
            old.looks_path("used"),
        ] {
            aged(&p, OLD_UNUSED + Duration::from_secs(60));
        }
        let beside = root.path().join("meshes/notes.mesh");
        std::fs::write(&beside, "mine").unwrap();
        aged(&beside, OLD_UNUSED * 2);
        std::fs::write(v1.join("notes.txt"), "mine").unwrap();
        aged(&v1.join("notes.txt"), OLD_UNUSED * 2);

        let c = Cache::under(root.path());
        assert!(!c.has("used") && c.get("used").is_none());
        c.put("new", &mesh_bytes(), &json!([])).unwrap();
        assert!(c.has("new") && !c.has("used"));
        assert!(c.path("new").starts_with(root.path().join("meshes/v2")));
        // An older ryueda still running keeps what it uses, and can write.
        assert!(old.get("used").is_some(), "in use");
        assert!(!old.path("unused").exists() && !old.looks_path("unused").exists());
        old.put("later", &mesh_bytes(), &json!([])).unwrap();
        assert!(old.get("later").is_some());
        // Nothing but a cache's own files goes.
        assert!(beside.is_file() && v1.join("notes.txt").is_file());
        // The folder goes with its last mesh.
        std::fs::remove_file(v1.join("notes.txt")).unwrap();
        for k in ["used", "later"] {
            aged(&old.path(k), OLD_UNUSED * 2);
        }
        c.put("newer", &mesh_bytes(), &json!([])).unwrap();
        assert!(!v1.exists() && beside.is_file());
    }

    /// A folder lists its files in any order, a mesh before its colours
    /// too: with this many, some are in each order on every disk.
    #[test]
    fn colours_newer_than_their_unused_mesh_go_with_it() {
        let root = tempfile::tempdir().unwrap();
        let v1 = root.path().join("meshes/v1");
        let old = Cache::at(v1.clone(), MAX_BYTES);
        for k in 0..32 {
            let k = format!("k{k}");
            old.put(&k, &mesh_bytes(), &json!([])).unwrap();
            aged(&old.path(&k), OLD_UNUSED * 2);
        }
        sweep(&v1, OLD_UNUSED);
        let left = std::fs::read_dir(&v1).map_or(0, Iterator::count);
        assert!(!v1.exists(), "{left} files left");
    }

    #[cfg(unix)]
    #[test]
    fn an_older_folder_that_is_a_link_is_left_alone() {
        let (root, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let there = Cache::at(other.path().to_path_buf(), MAX_BYTES);
        there.put("k", &mesh_bytes(), &json!([])).unwrap();
        aged(&there.path("k"), OLD_UNUSED * 2);
        std::fs::create_dir(root.path().join("meshes")).unwrap();
        let v1 = root.path().join("meshes/v1");
        std::os::unix::fs::symlink(other.path(), &v1).unwrap();
        let c = Cache::under(root.path());
        c.put("j", &mesh_bytes(), &json!([])).unwrap();
        assert!(c.has("j") && there.has("k"));
        assert!(v1.is_symlink());
        // A cache folder that is itself a link: its own `v1` is swept.
        let (home, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let old = Cache::at(disk.path().join("meshes/v1"), MAX_BYTES);
        old.put("k", &mesh_bytes(), &json!([])).unwrap();
        aged(&old.path("k"), OLD_UNUSED * 2);
        std::os::unix::fs::symlink(disk.path(), home.path().join("ryueda")).unwrap();
        let c = Cache::under(&home.path().join("ryueda"));
        c.put("j", &mesh_bytes(), &json!([])).unwrap();
        assert!(!old.has("k") && c.has("j"));
    }

    #[test]
    fn the_least_recently_used_go_first_past_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let one = mesh_bytes().len() as u64 + 2;
        let c = Cache::at(dir.path().to_path_buf(), 2 * one);
        let old = std::time::SystemTime::now() - Duration::from_secs(100);
        c.put("a", &mesh_bytes(), &json!([])).unwrap();
        std::fs::File::options()
            .append(true)
            .open(c.path("a"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        c.put("b", &mesh_bytes(), &json!([])).unwrap();
        c.put("c", &mesh_bytes(), &json!([])).unwrap();
        assert!(!c.has("a"), "the oldest is dropped");
        assert!(c.has("b") && c.has("c"));
    }

    fn wanted(key: &str) -> Wanted {
        Wanted {
            key: key.into(),
            source: Source::Step {
                path: "/m.step".into(),
                blake3: key.into(),
            },
        }
    }

    #[test]
    fn with_no_mesher_nothing_is_queued() {
        let dir = tempfile::tempdir().unwrap();
        let m = Models::new(Cache::at(dir.path().to_path_buf(), MAX_BYTES), None);
        assert_eq!(m.state(&wanted("k")), MeshState::NoMesher);
        m.queue(&[wanted("k")]);
        assert!(m.wait(Duration::from_secs(1)));
        assert!(m.take_told().is_empty());
    }

    /// #2153: a ryucad from before `mesh --step` is said once, with its
    /// version and the one needed, whatever the models; upgraded in its
    /// place, it meshes them.
    #[cfg(unix)]
    #[test]
    fn a_ryucad_too_old_is_said_once_and_an_upgraded_one_meshes() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("ryucad");
        let write = |body: &str| {
            ryu_doc::testing::write_program(&exe, &format!("#!/bin/sh\n{body}\n"));
        };
        write(
            r#"if [ "$1" = --version ]; then echo '{"ok":true,"result":{"ryucad":"0.13.2"}}'; exit; fi
echo '{"ok":false,"error":{"code":"usage","message":"unexpected argument --step"}}'; exit 2"#,
        );
        let m = Models::new(
            Cache::at(dir.path().join("cache"), MAX_BYTES),
            Some(exe.clone()),
        );
        let all: Vec<Wanted> = ["a", "b", "c", "d", "e", "f"].map(wanted).into();
        m.queue(&all);
        assert!(m.wait(Duration::from_secs(20)));
        let told = m.take_told();
        assert_eq!(told.len(), 1, "once, not per model: {told:?}");
        for w in &all {
            let MeshState::MesherTooOld(e) = m.state(w) else {
                panic!("{:?}", m.state(w));
            };
            assert_eq!(e["code"], "mesher_failed");
            assert_eq!(e["details"]["reason"], "too_old");
            assert_eq!(e["details"]["version"], "0.13.2");
            assert_eq!(e["details"]["needed"], crate::mesher::RYUCAD_NEEDED);
        }
        // The same ryucad isn't run again.
        m.refresh();
        m.queue(&all);
        assert!(m.take_told().is_empty());
        assert!(matches!(m.state(&all[0]), MeshState::MesherTooOld(_)));
        let fixture = dir.path().join("fixture.mesh");
        std::fs::write(&fixture, mesh_bytes()).unwrap();
        write(&format!(
            "while [ \"$1\" != \"--out\" ]; do shift; done\ncp {} \"$2\"\necho '{{\"ok\":true,\"result\":{{\"looks\":[]}}}}'",
            fixture.display()
        ));
        m.refresh();
        assert_eq!(m.state(&all[0]), MeshState::Pending);
        m.queue(&all);
        assert!(m.wait(Duration::from_secs(20)));
        // Each model's state on a failure, its error with it (#2589).
        let states: Vec<MeshState> = all.iter().map(|w| m.state(w)).collect();
        assert_eq!(states, vec![MeshState::Cached; all.len()]);
    }

    /// One model finds ryucad too old while another is still being meshed:
    /// the window is told once and asks again at once, and the other model
    /// is too old by then, not pending. Its own run tells nothing when it
    /// ends, so a window told `pending` would wait for good.
    #[cfg(unix)]
    #[test]
    fn a_model_still_being_meshed_is_too_old_once_another_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (exe, go) = (dir.path().join("ryucad"), dir.path().join("go"));
        ryu_doc::testing::write_program(
            &exe,
            &format!(
                r#"#!/bin/sh
if [ "$1" = --version ]; then echo '{{"ok":true,"result":{{"ryucad":"0.13.2"}}}}'; exit; fi
case "$*" in *slow*) while [ ! -e '{}' ]; do sleep 0.02; done;; esac
echo '{{"ok":false,"error":{{"code":"usage","message":"unexpected argument --step"}}}}'; exit 2
"#,
                go.display()
            ),
        );
        let cache = Cache::at(dir.path().join("cache"), MAX_BYTES);
        let m = Models::new(cache, Some(exe));
        let slow = Wanted {
            key: "slow".into(),
            source: Source::Step {
                path: "/slow.step".into(),
                blake3: "slow".into(),
            },
        };
        let all = [slow, wanted("fast")];
        m.queue(&all);
        let end = Instant::now() + Duration::from_secs(20);
        let told = loop {
            let told = m.take_told();
            if !told.is_empty() {
                break told;
            }
            assert!(Instant::now() < end, "nothing told");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!((told.len(), &told[0]["key"]), (1, &json!("fast")));
        for w in &all {
            let s = m.state(w);
            assert!(matches!(s, MeshState::MesherTooOld(_)), "{}: {s:?}", w.key);
        }
        std::fs::write(&go, "").unwrap();
        assert!(m.wait(Duration::from_secs(20)));
        assert!(m.take_told().is_empty(), "once, not per model");
        assert!(matches!(m.state(&all[0]), MeshState::MesherTooOld(_)));
    }

    /// ryucad removed while models wait for a mesher: they are dropped
    /// with nothing told, so each reads as having no mesher at once.
    #[cfg(unix)]
    #[test]
    fn a_model_queued_when_ryucad_goes_has_no_mesher() {
        let dir = tempfile::tempdir().unwrap();
        let (exe, go) = (dir.path().join("ryucad"), dir.path().join("go"));
        ryu_doc::testing::write_program(
            &exe,
            &format!(
                "#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.02; done\nexit 2\n",
                go.display()
            ),
        );
        let m = Models::new(Cache::at(dir.path().join("cache"), MAX_BYTES), Some(exe))
            .trying_after(&[]);
        let all: Vec<Wanted> = (0..WORKERS + 2).map(|n| wanted(&format!("k{n}"))).collect();
        m.queue(&all);
        assert!(all.iter().all(|w| m.state(w) == MeshState::Pending));
        // As `refresh` leaves it once ryucad isn't found.
        {
            let mut i = lock(&m.inner);
            i.exe = None;
            i.stamp = None;
        }
        let states: Vec<MeshState> = all.iter().map(|w| m.state(w)).collect();
        assert_eq!(states, vec![MeshState::NoMesher; all.len()]);
        std::fs::write(&go, "").unwrap();
        assert!(m.wait(Duration::from_secs(20)));
        let states: Vec<MeshState> = all.iter().map(|w| m.state(w)).collect();
        assert_eq!(states, vec![MeshState::NoMesher; all.len()]);
        // And none of the models it never ran for was told.
        assert!(m.take_told().len() <= WORKERS);
    }

    /// A stand-in ryucad whose every run adds a line to `count`, then does
    /// `body`, `$n` the run's number and `$model` the file asked; `mesh`
    /// in it writes a mesh and answers.
    #[cfg(unix)]
    struct Stand {
        dir: tempfile::TempDir,
        exe: PathBuf,
    }

    #[cfg(unix)]
    impl Stand {
        fn new(body: &str) -> Stand {
            let dir = tempfile::tempdir().unwrap();
            let s = Stand {
                exe: dir.path().join("ryucad"),
                dir,
            };
            std::fs::write(s.dir.path().join("fixture.mesh"), mesh_bytes()).unwrap();
            s.write(body);
            s
        }

        fn write(&self, body: &str) {
            let d = self.dir.path().display();
            ryu_doc::testing::write_program(
                &self.exe,
                &format!(
                    "#!/bin/sh\ncd {d}\necho x >> count\nn=$(wc -l < count)\nmodel=$3\nout=$5\n\
                     mesh() {{ cp fixture.mesh \"$out\"; echo '{{\"ok\":true,\"result\":{{\"looks\":[]}}}}'; exit; }}\n{body}\n"
                ),
            );
        }

        fn models(&self, waits: &[Duration]) -> Models {
            Models::new(
                Cache::at(self.dir.path().join("cache"), MAX_BYTES),
                Some(self.exe.clone()),
            )
            .trying_after(waits)
        }

        fn runs(&self) -> usize {
            std::fs::read_to_string(self.dir.path().join("count")).map_or(0, |t| t.lines().count())
        }
    }

    /// Short waits for the tests: as many as a session's.
    #[cfg(unix)]
    const SOON: [Duration; 3] = [Duration::from_millis(20); 3];
    #[cfg(unix)]
    const LONG: Duration = Duration::from_secs(30);

    /// #2589: a failure that passes leaves no model without its mesh, and
    /// nobody is told of it: the mesher killed, then silent, then well.
    #[cfg(unix)]
    #[test]
    fn a_failure_that_passes_is_tried_again() {
        let s = Stand::new("[ $n = 1 ] && kill -9 $$\n[ $n = 2 ] && exit 3\nmesh");
        let m = s.models(&SOON);
        m.queue(&[wanted("k")]);
        assert_eq!(m.state(&wanted("k")), MeshState::Pending);
        assert!(m.wait(LONG));
        assert_eq!(m.state(&wanted("k")), MeshState::Cached);
        assert_eq!(m.take_told(), [json!({"key": "k", "ok": true})]);
        assert_eq!(s.runs(), 3);
    }

    /// A run past its cap is stopped and tried again: once, then well; or
    /// every time, then left, saying so.
    #[cfg(unix)]
    #[test]
    fn a_run_past_its_cap_is_stopped_and_tried_again() {
        let cap = Duration::from_secs(2);
        // `exec`: the sleep is the process killed, none left behind.
        let s = Stand::new("[ $n = 1 ] && exec sleep 600\nmesh");
        let m = s.models(&SOON).held_to(cap);
        let start = Instant::now();
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        assert_eq!(m.state(&wanted("k")), MeshState::Cached);
        assert_eq!(s.runs(), 2);
        assert!(start.elapsed() >= cap);
        assert_eq!(m.take_told(), [json!({"key": "k", "ok": true})]);
        let s = Stand::new("exec sleep 600");
        let m = s.models(&SOON).held_to(Duration::from_millis(500));
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        let MeshState::Failed(e) = m.state(&wanted("k")) else {
            panic!("{:?}", m.state(&wanted("k")));
        };
        assert_eq!(e["details"]["reason"], "timeout");
        assert_eq!(e["details"]["tries"], 4);
    }

    /// One that doesn't pass ends: failed after the last try, told once
    /// with its cause and its tries, and not run again when asked.
    #[cfg(unix)]
    #[test]
    fn a_failure_that_stays_is_left_after_its_tries_with_its_cause() {
        let s = Stand::new("echo half an ans; exit 3");
        let m = s.models(&SOON);
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        let MeshState::Failed(e) = m.state(&wanted("k")) else {
            panic!("{:?}", m.state(&wanted("k")));
        };
        assert_eq!(e["details"]["reason"], "output");
        assert_eq!(e["details"]["tries"], 4);
        let cause = e["details"]["cause"].as_str().unwrap();
        assert!(
            cause.contains("exit status: 3") && cause.contains("half an ans"),
            "{cause}"
        );
        assert_eq!(m.take_told().len(), 1);
        m.refresh();
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        assert_eq!(s.runs(), 4);
        // Another ryucad: tried afresh.
        s.write("mesh");
        m.refresh();
        assert_eq!(m.state(&wanted("k")), MeshState::Pending);
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        assert_eq!(m.state(&wanted("k")), MeshState::Cached);
    }

    /// A model ryucad reads and refuses is run once, until ryucad changes;
    /// a file error of ryucad's own is tried again.
    #[cfg(unix)]
    #[test]
    fn a_model_ryucad_refuses_is_not_tried_again() {
        let refuse = |code: &str| {
            format!(r#"echo '{{"ok":false,"error":{{"code":"{code}","message":"no"}}}}'; exit 1"#)
        };
        let s = Stand::new(&refuse("step_unreadable"));
        let m = s.models(&SOON);
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        let MeshState::Failed(e) = m.state(&wanted("k")) else {
            panic!("{:?}", m.state(&wanted("k")));
        };
        assert_eq!(e["details"]["error"]["code"], "step_unreadable");
        assert!(e["details"].get("tries").is_none(), "{e}");
        m.refresh();
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        assert_eq!(s.runs(), 1);
        s.write(&format!("[ $n = 2 ] && {{ {}; }}\nmesh", refuse("io")));
        m.refresh();
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        assert_eq!(m.state(&wanted("k")), MeshState::Cached);
        assert_eq!(s.runs(), 3);
    }

    /// ryucad that can't be started, and a cache that can't be written,
    /// are tried again as well.
    #[cfg(unix)]
    #[test]
    fn a_start_or_a_disk_that_fails_is_tried_again() {
        use std::os::unix::fs::PermissionsExt;
        let s = Stand::new("mesh");
        std::fs::set_permissions(&s.exe, std::fs::Permissions::from_mode(0o644)).unwrap();
        let m = s.models(&SOON);
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        let MeshState::Failed(e) = m.state(&wanted("k")) else {
            panic!("{:?}", m.state(&wanted("k")));
        };
        assert_eq!(e["details"]["reason"], "spawn");
        assert_eq!(e["details"]["tries"], 4);
        assert!(
            e["details"]["cause"].as_str().unwrap().contains("denied"),
            "{e}"
        );
        assert_eq!(s.runs(), 0);
        // The cache's folder is a file until the second run removes it.
        let s = Stand::new("[ $n = 2 ] && rm cache\nmesh");
        std::fs::write(s.dir.path().join("cache"), "").unwrap();
        let m = s.models(&SOON);
        m.queue(&[wanted("k")]);
        assert!(m.wait(LONG));
        assert_eq!(m.state(&wanted("k")), MeshState::Cached);
        assert_eq!(s.runs(), 2);
    }

    /// A model waiting for its next try holds up neither the others nor
    /// whoever asks.
    #[cfg(unix)]
    #[test]
    fn others_are_meshed_while_one_waits() {
        let bad = Wanted {
            key: "bad".into(),
            source: Source::Step {
                path: "/bad.step".into(),
                blake3: "bad".into(),
            },
        };
        let s = Stand::new("[ $model = /bad.step ] && exit 3\nmesh");
        // Waits longer than the test may take.
        let m = s.models(&[Duration::from_secs(600)]);
        m.queue(std::slice::from_ref(&bad));
        let end = Instant::now() + LONG;
        while lock(&m.inner).later.is_empty() {
            assert!(Instant::now() < end, "never put off");
            std::thread::sleep(Duration::from_millis(5));
        }
        let all: Vec<Wanted> = ["a", "b", "c", "d", "e", "f"].map(wanted).into();
        m.queue(&all);
        while !all.iter().all(|w| m.state(w) == MeshState::Cached) {
            assert!(Instant::now() < end, "held up");
            assert_eq!(m.state(&bad), MeshState::Pending);
            std::thread::sleep(Duration::from_millis(5));
        }
        // One mesher waits, no more, and asking again starts none.
        while lock(&m.inner).busy > 1 {
            assert!(Instant::now() < end, "more than one waits");
            std::thread::sleep(Duration::from_millis(5));
        }
        m.queue(std::slice::from_ref(&bad));
        assert_eq!(lock(&m.inner).busy, 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_model_asked_twice_is_meshed_once_and_told() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("fixture.mesh");
        std::fs::write(&fixture, mesh_bytes()).unwrap();
        let count = dir.path().join("count");
        let exe = dir.path().join("ryucad");
        ryu_doc::testing::write_program(
            &exe,
            &format!(
                "#!/bin/sh\necho x >> {}\nwhile [ \"$1\" != \"--out\" ]; do shift; done\ncp {} \"$2\"\necho '{{\"ok\":true,\"result\":{{\"looks\":[]}}}}'\n",
                count.display(),
                fixture.display()
            ),
        );
        let m = Models::new(Cache::at(dir.path().join("cache"), MAX_BYTES), Some(exe));
        assert_eq!(m.state(&wanted("k")), MeshState::Pending);
        m.queue(&[wanted("k"), wanted("k")]);
        m.queue(&[wanted("k")]);
        assert!(m.wait(Duration::from_secs(20)));
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 1);
        assert_eq!(m.take_told(), [json!({"key": "k", "ok": true})]);
        assert_eq!(m.state(&wanted("k")), MeshState::Cached);
        assert_eq!(m.get("k").unwrap().0, mesh_bytes());
        assert!(m.take_told().is_empty());
    }
}
