//! Footprint models' meshes for the 3D board (ryueda 19.F, design 1361):
//! kept on disk under ryueda's cache folder, and made by a pool of
//! meshers off the request thread.
//!
//! [`Cache`] is `meshes/v1/<key>.mesh` (`ryucad.mesh.1` bytes) and
//! `<key>.looks.json` (the colours), written atomically, kept to
//! [`MAX_BYTES`] by dropping the least recently used (a read touches its
//! entry). An entry that doesn't decode is a miss, removed.
//!
//! [`Models`] is a session's: what each model's mesh is ([`MeshState`]),
//! a queue of models to mesh, and at most [`WORKERS`] threads each
//! running [`crate::mesher::mesh`]. A model is meshed once a session,
//! however many boards ask; each one finished is kept for the daemon to
//! tell (`model3d.meshed`) at its next settle.

use super::model3d::{MeshState, Wanted};
use crate::error::{Error, Result};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// The cache's folder below ryueda's cache folder.
pub const LAYOUT: &str = "meshes/v1";
/// The most the cache holds before it drops the least recently used.
pub const MAX_BYTES: u64 = 1 << 30;
/// Meshers at most at once.
pub const WORKERS: usize = 4;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Meshes on disk.
#[derive(Clone, Debug)]
pub struct Cache {
    dir: PathBuf,
    max: u64,
}

impl Cache {
    /// The cache in `dir`, kept to `max` bytes.
    pub fn at(dir: PathBuf, max: u64) -> Cache {
        Cache { dir, max }
    }

    /// The user's: `meshes/v1` under ryueda's cache folder, else this
    /// process's own folder under the system's temporary one.
    pub fn for_user() -> Cache {
        let dir = crate::parts::cache_root().map_or_else(
            |_| std::env::temp_dir().join(format!("ryueda-meshes-{}", std::process::id())),
            |r| r.join(LAYOUT),
        );
        Cache::at(dir, MAX_BYTES)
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
    busy: usize,
    /// Finished since last told: each key and its `ok` or `error`.
    told: Vec<Value>,
}

/// A session's models: their states, their meshers and what to tell.
#[derive(Clone)]
pub struct Models {
    inner: Arc<Mutex<Inner>>,
    /// Where meshers write before the cache takes the bytes.
    scratch: PathBuf,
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
                busy: 0,
                told: Vec::new(),
            })),
            scratch,
        }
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
        if let Some(s) = i.states.get(&w.key) {
            return s.clone();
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
            std::thread::spawn(move || me.work());
        }
    }

    /// A mesher's loop: takes queued models until none is left.
    fn work(&self) {
        loop {
            let (w, exe, cache, stamp) = {
                let mut i = lock(&self.inner);
                let Some(w) = i.queue.pop_front() else {
                    i.busy -= 1;
                    return;
                };
                (w, i.exe.clone(), i.cache.clone(), i.stamp.clone())
            };
            let Some(exe) = exe else { continue };
            let made = crate::mesher::mesh(&exe, &w.source, &self.scratch, crate::mesher::CAP)
                .and_then(|m| cache.put(&w.key, &m.bytes, &m.looks));
            let mut i = lock(&self.inner);
            match made {
                Ok(()) => {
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
                    if i.too_old.is_none() {
                        i.told.push(json!({"key": w.key, "ok": false, "error": e}));
                        i.too_old = Some(e);
                    }
                }
                Err(e) => {
                    let e = json!(e);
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

    /// Waits until nothing is queued or meshing, at most `limit`;
    /// whether it got there.
    pub fn wait(&self, limit: std::time::Duration) -> bool {
        let start = std::time::Instant::now();
        while start.elapsed() < limit {
            {
                let i = lock(&self.inner);
                if i.busy == 0 && i.queue.is_empty() {
                    return true;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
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

    #[test]
    fn the_least_recently_used_go_first_past_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let one = mesh_bytes().len() as u64 + 2;
        let c = Cache::at(dir.path().to_path_buf(), 2 * one);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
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
        assert!(m.wait(std::time::Duration::from_secs(1)));
        assert!(m.take_told().is_empty());
    }

    /// #2153: a ryucad from before `mesh --step` is said once, with its
    /// version and the one needed, whatever the models; upgraded in its
    /// place, it meshes them.
    #[cfg(unix)]
    #[test]
    fn a_ryucad_too_old_is_said_once_and_an_upgraded_one_meshes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("ryucad");
        let write = |body: &str| {
            std::fs::write(&exe, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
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
        assert!(m.wait(std::time::Duration::from_secs(20)));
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
        assert!(m.wait(std::time::Duration::from_secs(20)));
        assert!(all.iter().all(|w| m.state(w) == MeshState::Cached));
    }

    #[cfg(unix)]
    #[test]
    fn a_model_asked_twice_is_meshed_once_and_told() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("fixture.mesh");
        std::fs::write(&fixture, mesh_bytes()).unwrap();
        let count = dir.path().join("count");
        let exe = dir.path().join("ryucad");
        std::fs::write(
            &exe,
            format!(
                "#!/bin/sh\necho x >> {}\nwhile [ \"$1\" != \"--out\" ]; do shift; done\ncp {} \"$2\"\necho '{{\"ok\":true,\"result\":{{\"looks\":[]}}}}'\n",
                count.display(),
                fixture.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let m = Models::new(Cache::at(dir.path().join("cache"), MAX_BYTES), Some(exe));
        assert_eq!(m.state(&wanted("k")), MeshState::Pending);
        m.queue(&[wanted("k"), wanted("k")]);
        m.queue(&[wanted("k")]);
        assert!(m.wait(std::time::Duration::from_secs(20)));
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 1);
        assert_eq!(m.take_told(), [json!({"key": "k", "ok": true})]);
        assert_eq!(m.state(&wanted("k")), MeshState::Cached);
        assert_eq!(m.get("k").unwrap().0, mesh_bytes());
        assert!(m.take_told().is_empty());
    }
}
