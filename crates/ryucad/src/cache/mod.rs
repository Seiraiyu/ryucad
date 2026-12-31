//! The disk cache: results by the hashes of their inputs, in the OS cache
//! folder (never inside a project), shared by every project and daemon on
//! the machine.
//!
//! An entry is a file named by its key: a BLAKE3 of this build's identity
//! ([`build_identity`]: a release's versions and commit, the same on every
//! platform; a development build's versions, commit, target and
//! executable, so it never reads what another build wrote), the entry's
//! kind and the input hash the session already computes. It holds a
//! header, the identity that wrote it, a BLAKE3 of its payload and the
//! payload (so a remote cache can take it as it is, and `cache push` can
//! tell this build's entries from others'), and is written to a
//! temporary file then renamed into place, so a reader sees a whole entry
//! or none. It isn't synced: a cold rebuild of thousands of parts writes
//! hundreds of thousands of entries, and waiting on the disk for each
//! made it I/O bound. An entry a crash leaves short or empty fails its
//! hash and is a miss. Keys are content: two daemons writing one entry write the same
//! bytes, and a lost race costs nothing. A read whose header, length or
//! hash is wrong is a miss, and the entry is removed. Reading an entry
//! touches its time (once an hour at most), and trimming removes the least
//! recently read first, down to nine tenths of `cache.max_bytes`. A cache
//! that can't be written (a full disk) is skipped with one warning; the
//! cache can never change a result, only how soon it comes.
//!
//! A released build's cache may have a remote tier ([`remote`]): a shared
//! cache server named by `cache.remote`. A local miss asks it, and a sound
//! entry it answers is stored locally before it is used; what this
//! machine writes is queued for it. Development builds never use one.

pub mod remote;
pub mod results;
pub mod token;
pub mod wire;

use crate::error::{Code, Error, Result};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime};

/// Overrides the cache folder (tests, and anyone who wants another).
pub const CACHE_DIR_VAR: &str = "RYUCAD_CACHE_DIR";

/// The first bytes of every entry.
const MAGIC: &[u8] = b"ryucad.cache.2\n";

/// The first bytes of an entry an earlier build wrote, without its
/// identity: a miss, removed without a note.
const MAGIC_1: &[u8] = b"ryucad.cache.1\n";

/// The bytes before an entry's payload: the header, the identity, the
/// payload's BLAKE3 and its length.
pub const HEADER_LEN: usize = MAGIC.len() + 32 + 32 + 8;

/// The folder under the cache folder this format's entries live in.
const LAYOUT: &str = "v1";

/// A temporary file older than this was left by a writer that died.
const STALE_TEMP: Duration = Duration::from_secs(3600);

/// How old an entry's time must be before reading it touches it. Every
/// touch is an inode for the file system's next journal commit, which the
/// next synced project write waits for: a warm rebuild of the benchmark
/// project reads about 74,000 entries, and touching as many (1 to 1.3 s
/// of `utimensat`s, on cox-worker-4's ext4 over Ceph) made the first
/// project write after it about 200 to 300 ms slower (issue #235). Trimming only needs the order of
/// use to the hour.
const TOUCH_AFTER: Duration = Duration::from_secs(3600);

/// What an entry holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A body-making feature's solids.
    Feature,
    /// A join, cut or intersect's own body.
    Tool,
    /// A body's display mesh at one quality.
    Mesh,
    /// A drawing view's projection (`ryukei.projection.1`), by its placed
    /// bodies' hashes, their poses' bits and the view's. Kept on this
    /// machine only: the shared cache's protocol names the other three.
    Projection,
    /// A section view's cut body and its caps (`ryucad.section.2`), by
    /// the body's hash, its pose's bits and the cut's. Kept on this
    /// machine only, as projections are.
    Section,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Feature,
        Kind::Tool,
        Kind::Mesh,
        Kind::Projection,
        Kind::Section,
    ];

    /// Whether a shared cache holds entries of this kind.
    pub fn shared(self) -> bool {
        !matches!(self, Kind::Projection | Kind::Section)
    }

    /// Its folder, and its name in `cache.stats`.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Feature => "features",
            Kind::Tool => "tools",
            Kind::Mesh => "meshes",
            Kind::Projection => "projections",
            Kind::Section => "sections",
        }
    }

    /// The kind named `s` (its folder's name).
    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// How much the cache holds: entries and bytes, all and per kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub entries: u64,
    pub bytes: u64,
    pub kinds: Vec<(Kind, u64, u64)>,
}

impl Stats {
    pub fn to_json(&self) -> Value {
        let kinds: serde_json::Map<String, Value> = self
            .kinds
            .iter()
            .map(|(k, n, b)| (k.as_str().to_owned(), json!({"entries": n, "bytes": b})))
            .collect();
        json!({"entries": self.entries, "bytes": self.bytes, "kinds": kinds})
    }
}

/// A cache folder and the build reading and writing it.
#[derive(Debug)]
pub struct Disk {
    root: PathBuf,
    build: [u8; 32],
    /// Whether other machines' builds share `build` (a release's).
    shared: bool,
    /// Whether the one warning about failed writes has been given.
    warned: AtomicBool,
    /// Whether the one note about a corrupt entry has been given.
    noted: AtomicBool,
    /// Bytes written since the last trim.
    written: AtomicU64,
    /// Whether a background trim is running.
    trimming: Arc<AtomicBool>,
    /// What the cache may hold, in bytes.
    max_bytes: AtomicU64,
    /// The shared cache server behind this one, if any.
    remote: RwLock<Option<Arc<remote::Remote>>>,
    /// Keys of entries the remote gave this process: one that then doesn't
    /// decode counts against the remote.
    fetched: Mutex<BTreeSet<String>>,
    /// Keys a prefetch found the remote lacks: not asked for again one by
    /// one before they are built here.
    absent: Mutex<BTreeSet<String>>,
    /// Keys the remote wasn't asked for, or didn't answer for, as it is
    /// skipped: one then built here counts in `unasked`.
    skipped: Mutex<BTreeSet<String>>,
    /// Entries of its own (built here, not read) this process has stored.
    stored: AtomicU64,
    /// Of those, the ones built because the remote was skipped (#2548).
    unasked: AtomicU64,
}

/// The OS cache folder for ryucad, or `RYUCAD_CACHE_DIR`.
pub fn cache_dir() -> Result<PathBuf> {
    if let Some(d) = std::env::var_os(CACHE_DIR_VAR) {
        return Ok(PathBuf::from(d));
    }
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let none = || Error::new(Code::Io, "can't find the user's cache folder");
    if cfg!(windows) {
        return env("LOCALAPPDATA")
            .map(|d| d.join("ryucad").join("cache"))
            .ok_or_else(none);
    }
    let home = env("HOME");
    if cfg!(target_os = "macos") {
        return home
            .map(|h| h.join("Library/Caches/ryucad"))
            .ok_or_else(none);
    }
    env("XDG_CACHE_HOME")
        .or_else(|| home.map(|h| h.join(".cache")))
        .map(|d| d.join("ryucad"))
        .ok_or_else(none)
}

/// Claims a shared identity (64 hex digits) for a build that isn't a
/// release: tests of the remote cache, whose binaries are development
/// builds. Never set it for a build that isn't the release it names.
pub const IDENTITY_VAR: &str = "RYUCAD_CACHE_IDENTITY";

/// Who reads and writes entries: a build's identity, and whether builds on
/// other machines share it (a release's), so a remote cache may hold its
/// entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub bytes: [u8; 32],
    pub shared: bool,
}

impl Identity {
    /// An identity of this machine's alone.
    pub fn local(bytes: [u8; 32]) -> Identity {
        Identity {
            bytes,
            shared: false,
        }
    }
}

/// A released build's identity: the product versions and the commit
/// alone, so the same release on Linux, macOS and Windows, on any CPU,
/// shares every entry. ryukei's results are the same bits everywhere (the
/// golden hashes), and entries hold floats by their bits.
pub fn released_identity(ryucad: &str, ryukei: &str, ryustep: &str, commit: &str) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"ryucad.identity.1\0");
    for piece in [ryucad, ryukei, ryustep, commit] {
        h.update(&(piece.len() as u64).to_le_bytes());
        h.update(piece.as_bytes());
    }
    *h.finalize().as_bytes()
}

/// Whether a build is a release: stamped with a version (never the repo's
/// `0.0.0`, nor a dry run's `0.0.0-dev`) and built from the commit the
/// release workflow gave it (`RYUCAD_COMMIT`), not one read from a
/// checkout that may hold changes.
pub fn is_release(version: &str, commit: &str, commit_given: bool) -> bool {
    !version.starts_with("0.0.0") && commit_given && !commit.is_empty() && commit != "unknown"
}

/// This build's identity. A release's is [`released_identity`] and
/// shared; `RYUCAD_CACHE_IDENTITY` claims one; any other build's is its
/// versions, commit and target and the size and modification time of the
/// running executable, which every build changes. `None` when a
/// development build's executable can't be read.
pub fn build_identity() -> Option<Identity> {
    if let Some(hex) = std::env::var_os(IDENTITY_VAR) {
        match parse_hex32(&hex.to_string_lossy()) {
            Some(bytes) => {
                return Some(Identity {
                    bytes,
                    shared: true,
                });
            }
            None => eprintln!("ryucad: {IDENTITY_VAR} isn't 64 hex digits; ignoring it"),
        }
    }
    let v = crate::proto::VersionInfo::current();
    if is_release(&v.ryucad, &v.commit, env!("RYUCAD_COMMIT_GIVEN") == "1") {
        return Some(Identity {
            bytes: released_identity(&v.ryucad, &v.ryukei, ryustep::VERSION, &v.commit),
            shared: true,
        });
    }
    let exe = std::env::current_exe().ok()?;
    let meta = fs::metadata(exe).ok()?;
    let since = meta
        .modified()
        .ok()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?;
    let mut h = blake3::Hasher::new();
    for piece in [&v.ryucad, &v.ryukei, &v.commit, &v.target] {
        h.update(&(piece.len() as u64).to_le_bytes());
        h.update(piece.as_bytes());
    }
    h.update(&meta.len().to_le_bytes());
    h.update(&since.as_nanos().to_le_bytes());
    Some(Identity::local(*h.finalize().as_bytes()))
}

/// 32 bytes from 64 hex digits, either case.
pub fn parse_hex32(s: &str) -> Option<[u8; 32]> {
    let s = s.as_bytes();
    if s.len() != 64 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = [0; 32];
    for (i, pair) in s.chunks(2).enumerate() {
        out[i] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(out)
}

/// The default of `cache.max_bytes`: 10 GiB.
pub const DEFAULT_MAX_BYTES: u64 = 10 << 30;

fn io(what: &str, path: &Path, e: std::io::Error) -> Error {
    Error::new(Code::Io, format!("can't {what} {}: {e}", path.display()))
}

impl Disk {
    /// The cache in `root` (its entries under `root/v1`), for `build`, an
    /// identity of this machine's alone.
    pub fn open(root: impl Into<PathBuf>, build: [u8; 32]) -> Disk {
        Disk::open_as(root, Identity::local(build))
    }

    /// The cache in `root` for `identity`.
    pub fn open_as(root: impl Into<PathBuf>, identity: Identity) -> Disk {
        Disk {
            root: root.into().join(LAYOUT),
            build: identity.bytes,
            shared: identity.shared,
            warned: AtomicBool::new(false),
            noted: AtomicBool::new(false),
            written: AtomicU64::new(0),
            trimming: Arc::new(AtomicBool::new(false)),
            max_bytes: AtomicU64::new(DEFAULT_MAX_BYTES),
            remote: RwLock::new(None),
            fetched: Mutex::new(BTreeSet::new()),
            absent: Mutex::new(BTreeSet::new()),
            skipped: Mutex::new(BTreeSet::new()),
            stored: AtomicU64::new(0),
            unasked: AtomicU64::new(0),
        }
    }

    /// How many entries of its own (built here, not read from a remote)
    /// this process has stored.
    pub fn stored(&self) -> u64 {
        self.stored.load(Ordering::Relaxed)
    }

    /// How many of those were built because the remote was skipped, not
    /// because it lacked them.
    pub fn unasked(&self) -> u64 {
        self.unasked.load(Ordering::Relaxed)
    }

    /// The cache with `remote` behind it.
    pub fn with_remote(self, remote: Option<remote::Remote>) -> Disk {
        self.set_remote(remote);
        self
    }

    /// Puts `remote` behind the cache (or none), as `cache.remote` changes.
    pub fn set_remote(&self, remote: Option<remote::Remote>) {
        *self.remote.write().unwrap_or_else(|e| e.into_inner()) = remote.map(Arc::new);
    }

    /// The shared cache server behind this one, if any.
    pub fn remote(&self) -> Option<Arc<remote::Remote>> {
        self.remote
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The user's cache, for this build, bounded by `cache.max_bytes`;
    /// `None` when there is no cache folder or executable to name it by.
    /// This crate's own tests use one only where they name its folder.
    pub fn for_user() -> Option<Disk> {
        if cfg!(test) && std::env::var_os(CACHE_DIR_VAR).is_none() {
            return None;
        }
        let identity = build_identity()?;
        let disk = Disk::open_as(cache_dir().ok()?, identity);
        disk.set_max_bytes(max_bytes_preference());
        disk.set_remote(remote_preference(&identity));
        Some(disk)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The identity entries are keyed by.
    pub fn identity(&self) -> Identity {
        Identity {
            bytes: self.build,
            shared: self.shared,
        }
    }

    pub fn set_max_bytes(&self, max: u64) {
        self.max_bytes.store(max, Ordering::Relaxed);
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes.load(Ordering::Relaxed)
    }

    /// The key of `input`'s entry of `kind`: 64 hex digits.
    pub fn key(&self, kind: Kind, input: &[u8]) -> String {
        let mut h = blake3::Hasher::new();
        h.update(&self.build);
        h.update(kind.as_str().as_bytes());
        h.update(&[0]);
        h.update(input);
        h.finalize().to_hex().to_string()
    }

    fn path(&self, kind: Kind, key: &str) -> PathBuf {
        self.root.join(kind.as_str()).join(&key[..2]).join(key)
    }

    /// The payload of `input`'s entry of `kind`, if the cache holds a
    /// sound one. A corrupt entry is removed.
    /// A miss asks the remote, if there is one, and keeps what it answers.
    pub fn get(&self, kind: Kind, input: &[u8]) -> Option<Vec<u8>> {
        let key = self.key(kind, input);
        if let Some(mut entry) = self.get_entry(kind, &key) {
            entry.drain(..HEADER_LEN);
            return Some(entry);
        }
        if !kind.shared() || lock(&self.absent).contains(&key) {
            return None;
        }
        let entry = match self.remote()?.get(kind, &key) {
            remote::Answer::Held(entry) => entry,
            remote::Answer::Lacks => return None,
            remote::Answer::Skipped => {
                lock(&self.skipped).insert(key);
                return None;
            }
        };
        self.keep(kind, &key, &entry);
        Some(entry[HEADER_LEN..].to_vec())
    }

    /// Stores an entry the remote gave, and remembers it came from there.
    fn keep(&self, kind: Kind, key: &str, entry: &[u8]) {
        if let Err(e) = self.put_entry(kind, key, entry)
            && !self.warned.swap(true, Ordering::Relaxed)
        {
            eprintln!("ryucad: not writing to the cache: {}", e.message);
        }
        lock(&self.fetched).insert(key.to_owned());
    }

    /// Asks the remote, in one batch, for the entries of `kind` of `inputs`
    /// this cache doesn't hold, and keeps what it has: what a rebuild of a
    /// depth of features, or a batch of meshes, will read next.
    pub fn prefetch(&self, kind: Kind, inputs: &[Vec<u8>]) {
        let Some(remote) = self.remote().filter(|r| r.may_ask()) else {
            return;
        };
        let wanted: Vec<(Kind, String)> = inputs
            .iter()
            .map(|i| self.key(kind, i))
            .filter(|k| !self.path(kind, k).exists())
            .map(|k| (kind, k))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if wanted.is_empty() {
            return;
        }
        let mut lacking: BTreeSet<String> = wanted.into_iter().map(|(_, k)| k).collect();
        let got = remote.fetch(
            &lacking
                .iter()
                .map(|k| (kind, k.clone()))
                .collect::<Vec<_>>(),
        );
        for (kind, key, entry) in got.entries {
            self.keep(kind, &key, &entry);
            lacking.remove(&key);
        }
        // What it couldn't be asked for it may hold.
        for name in &got.unasked {
            if let Some((_, key)) = wire::parse_name(name) {
                lacking.remove(key);
            }
        }
        lock(&self.absent).append(&mut lacking);
    }

    /// The whole entry (header and all) of `kind` under `key`, if the cache
    /// holds a sound one, whatever identity wrote it (keys hold the
    /// identity already). Reading counts as using. A corrupt entry is
    /// removed, one an earlier build's format quietly.
    pub fn get_entry(&self, kind: Kind, key: &str) -> Option<Vec<u8>> {
        use std::io::Read;
        let path = self.path(kind, key);
        // One handle reads it, says when it was used and touches it: a
        // warm rebuild of design 192's benchmark reads about 100,000
        // entries, and every lookup by path costs (#238).
        let mut f = fs::File::open(&path).ok()?;
        let meta = f.metadata().ok();
        let mut bytes = Vec::with_capacity(meta.as_ref().map_or(0, |m| m.len() as usize));
        f.read_to_end(&mut bytes).ok()?;
        match parse(&bytes) {
            Ok(_) => {
                // Reading counts as using: trimming goes by this time, to
                // the hour (see [`TOUCH_AFTER`]).
                let now = SystemTime::now();
                let used = meta.map(|m| m.modified());
                let recent = used.is_some_and(|t| {
                    t.is_ok_and(|t| now.duration_since(t).unwrap_or_default() < TOUCH_AFTER)
                });
                // A handle opened to read may not set times (Windows' may
                // not); one opened to write does.
                if !recent
                    && f.set_modified(now).is_err()
                    && let Ok(w) = fs::File::options().write(true).open(&path)
                {
                    let _ = w.set_modified(now);
                }
                Some(bytes)
            }
            Err(Fault::Old) => {
                let _ = fs::remove_file(&path);
                None
            }
            Err(Fault::Bad) => {
                self.forget(&path);
                None
            }
        }
    }

    /// Removes a corrupt entry: one that failed its hash here, or whose
    /// payload a caller couldn't decode.
    pub fn discard(&self, kind: Kind, input: &[u8]) {
        let key = self.key(kind, input);
        self.forget(&self.path(kind, &key));
        let from_remote = lock(&self.fetched).remove(&key);
        if from_remote && let Some(r) = self.remote() {
            r.bad("it doesn't decode");
        }
    }

    fn forget(&self, path: &Path) {
        let _ = fs::remove_file(path);
        if !self.noted.swap(true, Ordering::Relaxed) {
            eprintln!(
                "ryucad: removed a corrupt cache entry, {}; it will be rebuilt",
                path.display()
            );
        }
    }

    /// Writes `payload` as `input`'s entry of `kind`, unless one is there.
    /// A failure is warned about once and otherwise ignored.
    pub fn put(&self, kind: Kind, input: &[u8], payload_bytes: &[u8]) {
        let key = self.key(kind, input);
        if self.path(kind, &key).exists() {
            return;
        }
        let bytes = entry(&self.build, payload_bytes);
        lock(&self.absent).remove(&key);
        let skipped = lock(&self.skipped).remove(&key);
        match self.put_entry(kind, &key, &bytes) {
            Ok(true) => {
                self.stored.fetch_add(1, Ordering::Relaxed);
                self.unasked
                    .fetch_add(u64::from(skipped), Ordering::Relaxed);
                if let Some(r) = self.remote().filter(|_| kind.shared()) {
                    r.send_later(kind, key, bytes);
                }
            }
            Ok(false) => {}
            Err(e) => {
                if !self.warned.swap(true, Ordering::Relaxed) {
                    eprintln!("ryucad: not writing to the cache: {}", e.message);
                }
            }
        }
    }

    /// Stores a whole entry (see [`entry`]) of `kind` under `key`, unless
    /// one is there; whether it wrote it. The caller has checked it
    /// ([`check`]). Trims in the background when enough was written.
    pub fn put_entry(&self, kind: Kind, key: &str, bytes: &[u8]) -> Result<bool> {
        let path = self.path(kind, key);
        if path.exists() {
            return Ok(false);
        }
        let n = write_entry(&path, bytes)?;
        let total = self.written.fetch_add(n, Ordering::Relaxed) + n;
        if total > self.max_bytes() / 16 {
            self.trim_in_background();
        }
        Ok(true)
    }

    /// The keys of the entries of `kind` that `identity` wrote, by reading
    /// each entry's header: what this build may push to a remote.
    pub fn keys_of(&self, kind: Kind, identity: &[u8; 32]) -> Vec<String> {
        use std::io::Read;
        let mut keys: Vec<String> = self
            .entries()
            .into_iter()
            .filter(|(k, ..)| *k == kind)
            .filter_map(|(_, path, ..)| {
                let mut head = [0; MAGIC.len() + 32];
                fs::File::open(&path).ok()?.read_exact(&mut head).ok()?;
                (head.starts_with(MAGIC) && &head[MAGIC.len()..] == identity)
                    .then(|| path.file_name()?.to_str().map(str::to_owned))
                    .flatten()
            })
            .collect();
        keys.sort();
        keys
    }

    /// Every entry file, with its kind, size and last use.
    fn entries(&self) -> Vec<(Kind, PathBuf, u64, SystemTime)> {
        let mut out = Vec::new();
        for kind in Kind::ALL {
            let Ok(shards) = fs::read_dir(self.root.join(kind.as_str())) else {
                continue;
            };
            for shard in shards.flatten() {
                let Ok(files) = fs::read_dir(shard.path()) else {
                    continue;
                };
                for f in files.flatten() {
                    let path = f.path();
                    let Ok(meta) = f.metadata() else {
                        continue;
                    };
                    let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    if path.extension().is_some_and(|e| e == "tmp") {
                        // A writer's, or a dead writer's.
                        if used.elapsed().is_ok_and(|age| age > STALE_TEMP) {
                            let _ = fs::remove_file(&path);
                        }
                        continue;
                    }
                    out.push((kind, path, meta.len(), used));
                }
            }
        }
        out
    }

    /// What the cache holds.
    pub fn stats(&self) -> Stats {
        let mut s = Stats {
            kinds: Kind::ALL.iter().map(|&k| (k, 0, 0)).collect(),
            ..Stats::default()
        };
        for (kind, _, len, _) in self.entries() {
            s.entries += 1;
            s.bytes += len;
            let k = s
                .kinds
                .iter_mut()
                .find(|(x, _, _)| *x == kind)
                .expect("every kind");
            k.1 += 1;
            k.2 += len;
        }
        s
    }

    /// How many entries are sound (their header, length and hash hold)
    /// and how many aren't, whatever build wrote them: what several
    /// daemons writing at once must leave.
    pub fn check(&self) -> (u64, u64) {
        let (mut sound, mut corrupt) = (0, 0);
        for (_, path, _, _) in self.entries() {
            match fs::read(&path).ok().as_deref().map(parse) {
                Some(Ok(_)) => sound += 1,
                _ => corrupt += 1,
            }
        }
        (sound, corrupt)
    }

    /// Removes every entry; returns what was removed.
    pub fn clear(&self) -> Stats {
        let before = self.stats();
        for (_, path, _, _) in self.entries() {
            let _ = fs::remove_file(path);
        }
        before
    }

    /// Removes the least recently used entries (ties by path) until the
    /// cache holds at most nine tenths of `max`, if it holds more than
    /// `max`. Returns how many it removed.
    pub fn trim(&self, max: u64) -> usize {
        let mut entries = self.entries();
        let mut total: u64 = entries.iter().map(|e| e.2).sum();
        if total <= max {
            return 0;
        }
        entries.sort_by(|a, b| (a.3, &a.1).cmp(&(b.3, &b.1)));
        let goal = max / 10 * 9;
        let mut removed = 0;
        for (_, path, len, _) in entries {
            if total <= goal {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total -= len;
                removed += 1;
            }
        }
        removed
    }

    /// Trims on a thread of its own, unless one is already trimming.
    pub fn trim_in_background(&self) {
        if self.trimming.swap(true, Ordering::AcqRel) {
            return;
        }
        self.written.store(0, Ordering::Relaxed);
        let trimmer = Disk {
            root: self.root.clone(),
            build: self.build,
            shared: self.shared,
            warned: AtomicBool::new(true),
            noted: AtomicBool::new(true),
            written: AtomicU64::new(0),
            trimming: Arc::clone(&self.trimming),
            max_bytes: AtomicU64::new(self.max_bytes()),
            remote: RwLock::new(None),
            fetched: Mutex::new(BTreeSet::new()),
            absent: Mutex::new(BTreeSet::new()),
            skipped: Mutex::new(BTreeSet::new()),
            stored: AtomicU64::new(0),
            unasked: AtomicU64::new(0),
        };
        std::thread::spawn(move || {
            trimmer.trim(trimmer.max_bytes());
            trimmer.trimming.store(false, Ordering::Release);
        });
    }
}

/// `ryucad cache push`: sends every entry of `kinds` this build wrote
/// that the remote lacks (asked with `has`), in parallel. Unlike reads
/// through the cache, the remote's errors are its own: no remote, a
/// development build, a token that may not write, or a server that can't
/// be reached fail it.
pub fn push(disk: &Disk, kinds: &[Kind]) -> Result<Value> {
    use rayon::prelude::*;
    let identity = disk.identity();
    if !identity.shared {
        return Err(Error::new(
            Code::InvalidParam,
            "a development build's entries are its own: only a released build pushes",
        ));
    }
    let remote = disk.remote().ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            "no shared cache is set: `ryucad config set cache.remote <url>`",
        )
    })?;
    let info = remote.info()?;
    if info["write"] != true {
        return Err(Error::new(
            Code::CacheRemoteRefused,
            format!(
                "the token may not write to the shared cache at {}",
                remote.url()
            ),
        )
        .with("url", remote.url()));
    }
    let mut out = serde_json::Map::new();
    let (mut pushed, mut bytes) = (0u64, 0u64);
    for &kind in kinds {
        let keys = disk.keys_of(kind, &identity.bytes);
        let names: Vec<String> = keys.iter().map(|k| wire::name(kind, k)).collect();
        let held: BTreeSet<String> = remote
            .has(&names)
            .ok_or_else(|| remote.problem().expect("a failure skips it"))?
            .into_iter()
            .collect();
        let missing: Vec<&String> = keys
            .iter()
            .filter(|k| !held.contains(&wire::name(kind, k)))
            .collect();
        let sent: Vec<u64> = missing
            .par_iter()
            .filter_map(|k| disk.get_entry(kind, k).map(|e| (k, e)))
            .map(|(k, e)| remote.put(kind, k, &e).map(|_| e.len() as u64))
            .collect::<Result<_>>()?;
        let n: u64 = sent.iter().sum();
        pushed += sent.len() as u64;
        bytes += n;
        out.insert(
            kind.as_str().to_owned(),
            json!({"local": keys.len(), "held": held.len(), "pushed": sent.len(), "bytes": n}),
        );
    }
    Ok(json!({"url": remote.url(), "pushed": pushed, "bytes": bytes, "kinds": out}))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The remote `cache.remote` names, for a cache keyed by `identity`: none
/// for a development build's (only releases share entries), or when the
/// preference is empty.
pub fn remote_preference(identity: &Identity) -> Option<remote::Remote> {
    let url = crate::config::user("cache.remote");
    let url = url.as_str().filter(|u| !u.is_empty())?;
    if !identity.shared {
        return None;
    }
    Some(remote::Remote::new(remote::Options {
        url: url.to_owned(),
        token: token::token().map(|(t, _)| t),
        write: crate::config::user("cache.remote_write")
            .as_bool()
            .unwrap_or(true),
        timeout: Duration::from_millis(
            crate::config::user("cache.remote_timeout_ms")
                .as_u64()
                .unwrap_or(2000),
        ),
        backoff: Duration::from_secs(2),
        identity: identity.bytes,
    }))
}

/// `cache.max_bytes` from the user's preferences.
pub fn max_bytes_preference() -> u64 {
    crate::config::user("cache.max_bytes")
        .as_u64()
        .unwrap_or(DEFAULT_MAX_BYTES)
}

/// Why an entry's bytes aren't sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// An earlier build's format.
    Old,
    /// A wrong header, length or hash.
    Bad,
}

/// An entry's identity and payload, if its header, length and hash are
/// sound.
fn parse(bytes: &[u8]) -> core::result::Result<(&[u8; 32], &[u8]), Fault> {
    if bytes.starts_with(MAGIC_1) {
        return Err(Fault::Old);
    }
    let rest = bytes.strip_prefix(MAGIC).ok_or(Fault::Bad)?;
    let (identity, rest) = rest.split_first_chunk::<32>().ok_or(Fault::Bad)?;
    let (hash, rest) = rest.split_first_chunk::<32>().ok_or(Fault::Bad)?;
    let (len, payload) = rest.split_first_chunk::<8>().ok_or(Fault::Bad)?;
    if u64::from_le_bytes(*len) != payload.len() as u64 || blake3::hash(payload).as_bytes() != hash
    {
        return Err(Fault::Bad);
    }
    Ok((identity, payload))
}

/// The identity that wrote an entry, if its bytes are sound: what a
/// remote cache checks of what it is sent, and a client of what it gets.
pub fn check(bytes: &[u8]) -> Option<[u8; 32]> {
    parse(bytes).ok().map(|(identity, _)| *identity)
}

/// An entry's bytes: the header, `identity`, the payload's BLAKE3 and
/// length, and the payload.
pub fn entry(identity: &[u8; 32], payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER_LEN + payload.len());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(identity);
    bytes.extend_from_slice(blake3::hash(payload).as_bytes());
    bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// Writes an entry's bytes at `path` through a temporary file beside it,
/// not synced (a crash leaves at worst an entry that fails its hash);
/// returns the bytes written.
fn write_entry(path: &Path, bytes: &[u8]) -> Result<u64> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().expect("entries live in a shard");
    fs::create_dir_all(dir).map_err(|e| io("create", dir, e))?;
    let tmp = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        drop(f);
        fs::rename(&tmp, path)?;
        #[cfg(target_os = "linux")]
        start_writeback(path);
        Ok(())
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(io("write", path, e));
    }
    Ok(bytes.len() as u64)
}

/// Asks for a new entry's data to start going to disk, so the cache's
/// unsynced entries don't wait for the kernel: on ext4 (data=ordered) a
/// journal commit, which any sync starts, first writes every dirty entry,
/// and creates and renames wait for it. After a cold rebuild hundreds of
/// MB were still dirty, and an edit's writes stalled for up to 0.9 s
/// behind them (issue #235). Linux only, and only a hint: nothing is synced.
///
/// The hints wait until the cache's writes have been quiet for
/// [`WRITEBACK_QUIET`], then run on a thread of their own, oldest first,
/// stopping again whenever writes start. Given on the rebuild's threads,
/// `sync_file_range` waited whenever the disk's queue was full, and a cold
/// rebuild of design 192's benchmark took twice as long; given during the
/// rebuild on a thread of its own, its writeback still competed with the
/// rebuild for the disk (45% longer). After it, the cache drains while
/// nothing else writes, before the next edit. At most
/// [`WRITEBACK_QUEUE`] paths wait; past that a hint is dropped, and the
/// kernel's own writeback still comes.
#[cfg(target_os = "linux")]
fn start_writeback(path: &Path) {
    use std::collections::VecDeque;
    use std::os::fd::AsRawFd;
    use std::sync::{Condvar, OnceLock};
    use std::time::Instant;
    struct Queue {
        state: Mutex<(VecDeque<PathBuf>, Instant)>,
        ready: Condvar,
    }
    static QUEUE: OnceLock<Option<&'static Queue>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let q: &'static Queue = Box::leak(Box::new(Queue {
            state: Mutex::new((VecDeque::new(), Instant::now())),
            ready: Condvar::new(),
        }));
        std::thread::Builder::new()
            .name("ryucad-writeback".into())
            .spawn(move || {
                loop {
                    let path = {
                        let mut st = q.state.lock().unwrap_or_else(|p| p.into_inner());
                        loop {
                            if st.0.is_empty() {
                                st = q.ready.wait(st).unwrap_or_else(|p| p.into_inner());
                                continue;
                            }
                            let quiet = st.1.elapsed();
                            if quiet >= WRITEBACK_QUIET {
                                break st.0.pop_front().expect("not empty");
                            }
                            st = q
                                .ready
                                .wait_timeout(st, WRITEBACK_QUIET - quiet)
                                .unwrap_or_else(|p| p.into_inner())
                                .0;
                        }
                    };
                    // A file trimmed since needs nothing.
                    if let Ok(f) = fs::File::open(&path) {
                        // SAFETY: `f` is an open file for the whole call;
                        // the flag only asks the kernel to start writing
                        // its dirty pages.
                        unsafe {
                            libc::sync_file_range(f.as_raw_fd(), 0, 0, libc::SYNC_FILE_RANGE_WRITE);
                        }
                    }
                }
            })
            .ok()
            .map(|_| q)
    });
    if let Some(q) = queue {
        let mut st = q.state.lock().unwrap_or_else(|p| p.into_inner());
        st.1 = Instant::now();
        if st.0.len() < WRITEBACK_QUEUE {
            st.0.push_back(path.to_path_buf());
            q.ready.notify_one();
        }
    }
}

/// Paths waiting for [`start_writeback`]'s thread at most (about 15 MB of
/// paths; design 192's benchmark writes about 100,000 entries).
#[cfg(target_os = "linux")]
const WRITEBACK_QUEUE: usize = 131_072;

/// How long the cache's writes must have been quiet before its hints run.
#[cfg(target_os = "linux")]
const WRITEBACK_QUIET: Duration = Duration::from_millis(250);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_written_reads_back_whole_and_leaves_nothing_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ab").join("entry");
        // Large enough to span many pages, so writeback starts mid-file.
        let bytes: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(write_entry(&path, &bytes).unwrap(), bytes.len() as u64);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        // Written again over itself, as a second build of one key would.
        assert_eq!(write_entry(&path, b"again").unwrap(), 5);
        assert_eq!(fs::read(&path).unwrap(), b"again");
        let names: Vec<_> = fs::read_dir(dir.path().join("ab"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["entry"], "no temporary file left");
    }

    fn disk(dir: &Path) -> Disk {
        Disk::open(dir, [7; 32])
    }

    fn set_used(d: &Disk, kind: Kind, input: &[u8], secs: u64) {
        let path = d.path(kind, &d.key(kind, input));
        let f = fs::File::options().write(true).open(path).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn entries_come_back_and_misses_are_none() {
        let dir = tempfile::tempdir().unwrap();
        let d = disk(dir.path());
        assert_eq!(d.get(Kind::Feature, b"a"), None);
        d.put(Kind::Feature, b"a", b"payload");
        assert_eq!(d.get(Kind::Feature, b"a").as_deref(), Some(&b"payload"[..]));
        assert_eq!(d.get(Kind::Tool, b"a"), None, "kinds are apart");
        let other = Disk::open(dir.path(), [8; 32]);
        assert_eq!(other.get(Kind::Feature, b"a"), None, "builds are apart");
        let again = disk(dir.path());
        assert_eq!(
            again.get(Kind::Feature, b"a").as_deref(),
            Some(&b"payload"[..]),
            "another daemon of the same build shares it"
        );
        d.put(Kind::Feature, b"empty", b"");
        assert_eq!(d.get(Kind::Feature, b"empty").as_deref(), Some(&b""[..]));
    }

    #[test]
    fn corrupt_entries_are_misses_and_go() {
        let dir = tempfile::tempdir().unwrap();
        let d = disk(dir.path());
        d.put(Kind::Mesh, b"m", b"some bytes");
        let path = d.path(Kind::Mesh, &d.key(Kind::Mesh, b"m"));
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(&path, &bytes).unwrap();
        assert_eq!(d.get(Kind::Mesh, b"m"), None);
        assert!(!path.exists());
        d.put(Kind::Mesh, b"m", b"some bytes");
        fs::write(&path, b"ryucad.cache.0\n").unwrap();
        assert_eq!(d.get(Kind::Mesh, b"m"), None);
        // An earlier build's entry goes quietly.
        d.noted.store(false, Ordering::Relaxed);
        d.put(Kind::Mesh, b"m", b"some bytes");
        fs::write(&path, b"ryucad.cache.1\nanything").unwrap();
        assert_eq!(d.get(Kind::Mesh, b"m"), None);
        assert!(!path.exists());
        assert!(
            !d.noted.load(Ordering::Relaxed),
            "no note for an old format"
        );
        d.put(Kind::Mesh, b"m", b"some bytes");
        let whole = fs::read(&path).unwrap();
        fs::write(&path, &whole[..whole.len() - 2]).unwrap();
        assert_eq!(d.get(Kind::Mesh, b"m"), None, "cut short");
        // What a crash can leave of an entry that wasn't synced.
        d.put(Kind::Mesh, b"m", b"some bytes");
        fs::write(&path, b"").unwrap();
        assert_eq!(d.get(Kind::Mesh, b"m"), None, "empty");
        d.put(Kind::Mesh, b"m", b"some bytes");
        d.discard(Kind::Mesh, b"m");
        assert!(!path.exists());
    }

    #[test]
    fn stats_count_and_clear_empties() {
        let dir = tempfile::tempdir().unwrap();
        let d = disk(dir.path());
        d.put(Kind::Feature, b"a", &[1; 100]);
        d.put(Kind::Feature, b"b", &[1; 10]);
        d.put(Kind::Mesh, b"a", &[1; 1000]);
        let s = d.stats();
        assert_eq!(s.entries, 3);
        let header = HEADER_LEN as u64;
        assert_eq!(s.bytes, 1110 + 3 * header);
        assert_eq!(s.kinds[0], (Kind::Feature, 2, 110 + 2 * header));
        assert_eq!(s.kinds[1], (Kind::Tool, 0, 0));
        assert_eq!(
            s.to_json()["kinds"]["meshes"],
            json!({"entries": 1, "bytes": 1000 + header})
        );
        assert_eq!(d.clear(), s);
        assert_eq!(d.stats().entries, 0);
        assert_eq!(d.get(Kind::Mesh, b"a"), None);
    }

    #[test]
    fn trimming_removes_the_least_recently_read_first() {
        let dir = tempfile::tempdir().unwrap();
        let d = disk(dir.path());
        let header = HEADER_LEN as u64;
        for (i, input) in [b"a", b"b", b"c", b"d"].iter().enumerate() {
            d.put(Kind::Feature, *input, &[0; 1000]);
            set_used(&d, Kind::Feature, *input, 1000 + i as u64);
        }
        // Read `a` again: it is now the most recent.
        assert!(d.get(Kind::Feature, b"a").is_some());
        let each = 1000 + header;
        assert_eq!(d.trim(4 * each), 0, "within the bound");
        assert_eq!(d.trim(3 * each), 2, "down to nine tenths");
        assert!(d.get(Kind::Feature, b"b").is_none());
        assert!(d.get(Kind::Feature, b"c").is_none());
        assert!(d.get(Kind::Feature, b"d").is_some());
        assert!(d.get(Kind::Feature, b"a").is_some());
    }

    #[test]
    fn reading_touches_an_entry_only_once_an_hour() {
        let dir = tempfile::tempdir().unwrap();
        let d = disk(dir.path());
        let used = |input: &[u8]| {
            fs::metadata(d.path(Kind::Feature, &d.key(Kind::Feature, input)))
                .unwrap()
                .modified()
                .unwrap()
        };
        d.put(Kind::Feature, b"a", b"payload");
        d.put(Kind::Feature, b"b", b"payload");
        let recent = SystemTime::now() - Duration::from_secs(600);
        let secs = recent
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        set_used(&d, Kind::Feature, b"a", secs);
        set_used(&d, Kind::Feature, b"b", secs - 3600);
        assert!(d.get(Kind::Feature, b"a").is_some());
        assert!(d.get(Kind::Feature, b"b").is_some());
        assert_eq!(
            used(b"a"),
            SystemTime::UNIX_EPOCH + Duration::from_secs(secs),
            "read ten minutes after its last use: left alone"
        );
        assert!(used(b"b") > recent, "read seventy minutes after: touched");
    }

    #[test]
    fn a_dead_writers_temporary_files_go_and_others_stay() {
        let dir = tempfile::tempdir().unwrap();
        let d = disk(dir.path());
        d.put(Kind::Tool, b"t", b"x");
        let shard = d.path(Kind::Tool, &d.key(Kind::Tool, b"t"));
        let shard = shard.parent().unwrap();
        let old = shard.join("dead.1.0.tmp");
        let new = shard.join("live.2.0.tmp");
        fs::write(&old, b"half").unwrap();
        fs::write(&new, b"half").unwrap();
        let f = fs::File::options().write(true).open(&old).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        assert_eq!(d.stats().entries, 1);
        assert!(!old.exists());
        assert!(new.exists());
    }

    #[test]
    fn writers_at_once_leave_one_sound_entry() {
        let dir = tempfile::tempdir().unwrap();
        let payload: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    let d = disk(dir.path());
                    for _ in 0..20 {
                        d.put(Kind::Feature, b"same", &payload);
                        let read = d.get(Kind::Feature, b"same");
                        assert!(read.is_none_or(|r| r == payload), "a whole entry or none");
                    }
                });
            }
        });
        let d = disk(dir.path());
        assert_eq!(d.check(), (1, 0), "one entry, sound, no writer's file left");
        assert_eq!(d.get(Kind::Feature, b"same").unwrap(), payload);
        let path = d.path(Kind::Feature, &d.key(Kind::Feature, b"same"));
        let mut bytes = fs::read(&path).unwrap();
        bytes[MAGIC.len() + 32] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert_eq!(d.check(), (0, 1));
    }

    #[test]
    fn an_unwritable_cache_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the cache's folder should be.
        fs::write(dir.path().join("v1"), b"in the way").unwrap();
        let d = disk(dir.path());
        d.put(Kind::Feature, b"a", b"x");
        assert_eq!(d.get(Kind::Feature, b"a"), None);
        assert!(d.warned.load(Ordering::Relaxed));
        assert_eq!(d.stats().entries, 0);
    }

    #[test]
    fn entries_name_who_wrote_them() {
        let dir = tempfile::tempdir().unwrap();
        let d = disk(dir.path());
        let other = Disk::open(dir.path(), [9; 32]);
        d.put(Kind::Feature, b"a", b"mine");
        d.put(Kind::Feature, b"b", b"mine too");
        other.put(Kind::Feature, b"a", b"theirs");
        d.put(Kind::Tool, b"t", b"a tool");
        let mut mine = vec![d.key(Kind::Feature, b"a"), d.key(Kind::Feature, b"b")];
        mine.sort();
        assert_eq!(d.keys_of(Kind::Feature, &[7; 32]), mine);
        assert_eq!(
            d.keys_of(Kind::Feature, &[9; 32]),
            vec![other.key(Kind::Feature, b"a")]
        );
        assert_eq!(d.keys_of(Kind::Tool, &[7; 32]).len(), 1);
        // A whole entry comes back as written and checks.
        let key = d.key(Kind::Feature, b"a");
        let bytes = d.get_entry(Kind::Feature, &key).unwrap();
        assert_eq!(bytes, entry(&[7; 32], b"mine"));
        assert_eq!(check(&bytes), Some([7; 32]));
        let mut broken = bytes.clone();
        broken[HEADER_LEN] ^= 1;
        assert_eq!(check(&broken), None);
        assert_eq!(check(&bytes[..HEADER_LEN - 1]), None);
        // Stored under another cache's key as it is.
        let there = Disk::open(dir.path().join("there"), [1; 32]);
        assert!(there.put_entry(Kind::Feature, &key, &bytes).unwrap());
        assert!(
            !there.put_entry(Kind::Feature, &key, &bytes).unwrap(),
            "held"
        );
        assert_eq!(there.get_entry(Kind::Feature, &key).unwrap(), bytes);
        assert_eq!(Kind::parse("meshes"), Some(Kind::Mesh));
        assert_eq!(Kind::parse("mesh"), None);
    }

    /// A disk of the remote tests' identity over `fake`.
    fn remote_disk(dir: &Path, fake: &remote::fake::Fake, token: &str) -> Disk {
        let o = remote::tests::options(fake, Some(token));
        Disk::open_as(
            dir,
            Identity {
                bytes: remote::tests::ME,
                shared: true,
            },
        )
        .with_remote(Some(remote::Remote::new(o)))
    }

    #[test]
    fn misses_read_through_and_writes_go_behind() {
        use remote::fake::{Fake, WRITE};
        let fake = Fake::start();
        let dir = tempfile::tempdir().unwrap();
        let a = remote_disk(&dir.path().join("a"), &fake, WRITE);
        a.put(Kind::Feature, b"in", b"built on a");
        assert!(a.remote().unwrap().flush(Duration::from_secs(10)));
        assert_eq!(fake.held(), 1);
        a.put(Kind::Feature, b"in", b"built on a");
        assert!(a.remote().unwrap().flush(Duration::from_secs(10)));
        assert_eq!(fake.count("PUT", "/v1/"), 1, "held locally: not sent again");
        // Another machine, empty, reads it through and keeps it.
        let b = remote_disk(&dir.path().join("b"), &fake, WRITE);
        assert_eq!(
            b.get(Kind::Feature, b"in").as_deref(),
            Some(&b"built on a"[..])
        );
        let gets = fake.count("GET", "/v1/");
        assert_eq!(
            b.get(Kind::Feature, b"in").as_deref(),
            Some(&b"built on a"[..])
        );
        assert_eq!(fake.count("GET", "/v1/"), gets, "the second read is local");
        assert_eq!(b.stats().entries, 1);
        assert_eq!(b.get(Kind::Feature, b"nothing"), None);
        // A development build's cache is never given one.
        assert!(remote_preference(&Identity::local([1; 32])).is_none());
    }

    #[test]
    fn a_remote_entry_that_doesnt_decode_counts_against_it() {
        use remote::fake::{Fake, WRITE};
        let fake = Fake::start();
        let dir = tempfile::tempdir().unwrap();
        let a = remote_disk(&dir.path().join("a"), &fake, WRITE);
        a.put(Kind::Mesh, b"m", b"not a mesh");
        assert!(a.remote().unwrap().flush(Duration::from_secs(10)));
        let b = remote_disk(&dir.path().join("b"), &fake, WRITE);
        assert!(b.get(Kind::Mesh, b"m").is_some());
        b.discard(Kind::Mesh, b"m");
        assert_eq!(b.remote().unwrap().stats()["bad"], 1);
        // A local entry discarded isn't the remote's fault.
        b.put(Kind::Mesh, b"local", b"x");
        b.discard(Kind::Mesh, b"local");
        assert_eq!(b.remote().unwrap().stats()["bad"], 1);
    }

    #[test]
    fn a_prefetch_asks_once_for_what_is_missing() {
        use remote::fake::{Fake, WRITE};
        let fake = Fake::start();
        let dir = tempfile::tempdir().unwrap();
        let a = remote_disk(&dir.path().join("a"), &fake, WRITE);
        let inputs: Vec<Vec<u8>> = (0..40u32).map(|i| i.to_le_bytes().to_vec()).collect();
        for i in &inputs[..30] {
            a.put(Kind::Feature, i, i);
        }
        assert!(a.remote().unwrap().flush(Duration::from_secs(10)));
        let b = remote_disk(&dir.path().join("b"), &fake, WRITE);
        b.put(Kind::Feature, &inputs[0], &inputs[0]);
        b.prefetch(Kind::Feature, &inputs);
        assert_eq!(fake.count("POST", "/v1/has"), 1);
        assert_eq!(fake.count("POST", "/v1/get"), 1);
        assert_eq!(b.stats().entries, 30);
        let gets = fake.count("GET", "/v1/");
        for i in &inputs[..30] {
            assert_eq!(b.get(Kind::Feature, i).as_deref(), Some(&i[..]));
        }
        assert_eq!(fake.count("GET", "/v1/"), gets, "all local now");
        // Everything held: nothing asked.
        b.prefetch(Kind::Feature, &inputs[..30]);
        assert_eq!(fake.count("POST", "/v1/has"), 1);
        // What it lacked isn't asked for again before it is built here.
        assert_eq!(b.get(Kind::Feature, &inputs[35]), None);
        assert_eq!(fake.count("GET", "/v1/"), gets);
        b.put(Kind::Feature, &inputs[35], b"built on b");
        assert_eq!(
            b.get(Kind::Feature, &inputs[35]).as_deref(),
            Some(&b"built on b"[..])
        );
    }

    /// A cache of forty features the team built, and an empty disk before
    /// it whose skips never end by themselves unless `backoff` says so:
    /// nothing here depends on how fast the machine is.
    fn forty(dir: &Path, backoff: Duration) -> (remote::fake::Fake, Disk, Vec<Vec<u8>>) {
        use remote::fake::{Fake, READ, WRITE};
        let fake = Fake::start();
        let a = remote_disk(&dir.join("a"), &fake, WRITE);
        let inputs: Vec<Vec<u8>> = (0..40u32).map(|i| i.to_le_bytes().to_vec()).collect();
        for i in &inputs {
            a.put(Kind::Feature, i, i);
        }
        assert!(a.remote().unwrap().flush(Duration::from_secs(60)));
        let b = remote_disk(&dir.join("b"), &fake, READ);
        b.set_remote(Some(remote::Remote::new(remote::Options {
            write: false,
            timeout: Duration::from_secs(2),
            backoff,
            ..remote::tests::options(&fake, Some(READ))
        })));
        (fake, b, inputs)
    }

    /// Every input read, or built where the cache gives nothing; how many
    /// were fetched, built, and built because the remote was skipped.
    fn read_or_build(d: &Disk, inputs: &[Vec<u8>]) -> (usize, u64, u64) {
        let mut fetched = 0;
        for i in inputs {
            match d.get(Kind::Feature, i) {
                Some(got) => {
                    assert_eq!(&got, i, "the same bytes, fetched");
                    fetched += 1;
                }
                None => d.put(Kind::Feature, i, i),
            }
            assert_eq!(d.get(Kind::Feature, i).as_deref(), Some(&i[..]));
        }
        (fetched, d.stored(), d.unasked())
    }

    const NEVER: Duration = Duration::from_secs(3600);

    /// #2548: one slow answer among many is asked for again, and nothing
    /// is built for it.
    #[test]
    fn one_slow_answer_doesnt_skip_the_remote() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, b, inputs) = forty(dir.path(), NEVER);
        fake.with(|s| s.mute = 10..11);
        assert_eq!(read_or_build(&b, &inputs), (40, 0, 0));
        assert_eq!(fake.count("GET", "/v1/"), 41);
        // In a batch too.
        let c = remote_disk(&dir.path().join("c"), &fake, remote::fake::READ);
        c.set_remote(b.remote().map(|_| {
            remote::Remote::new(remote::Options {
                timeout: Duration::from_secs(2),
                backoff: NEVER,
                ..remote::tests::options(&fake, Some(remote::fake::READ))
            })
        }));
        // `has` is answered, the first `get` isn't.
        fake.with(|s| s.mute = 42..43);
        c.prefetch(Kind::Feature, &inputs);
        assert_eq!(c.stats().entries, 40);
        assert_eq!(fake.count("POST", "/v1/get"), 2);
    }

    /// One dead from the start is asked once, as before.
    #[test]
    fn a_dead_remote_is_asked_once() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, b, inputs) = forty(dir.path(), NEVER);
        fake.with(|s| s.mute = 0..usize::MAX);
        b.prefetch(Kind::Feature, &inputs);
        assert_eq!(read_or_build(&b, &inputs), (0, 40, 40));
        assert_eq!(fake.count("POST", "/v1/") + fake.count("GET", "/v1/"), 1);
    }

    /// One that dies halfway is asked once more, then skipped.
    #[test]
    fn a_remote_that_dies_halfway_is_asked_once_more() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, b, inputs) = forty(dir.path(), NEVER);
        fake.with(|s| s.mute = 25..usize::MAX);
        assert_eq!(read_or_build(&b, &inputs), (25, 15, 15));
        assert_eq!(fake.count("GET", "/v1/"), 27);
    }

    /// What the remote lacks isn't counted as skipped, and an error it
    /// answers with is not asked for again.
    #[test]
    fn what_a_remote_lacks_is_not_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, b, mut inputs) = forty(dir.path(), NEVER);
        inputs.truncate(30);
        inputs.extend((100..105u32).map(|i| i.to_le_bytes().to_vec()));
        assert_eq!(read_or_build(&b, &inputs), (30, 5, 0));
        let asked = fake.count("GET", "/v1/");
        fake.with(|s| s.fail = Some(503));
        let more = [vec![200], vec![201]];
        assert_eq!(read_or_build(&b, &more), (0, 7, 2));
        assert_eq!(fake.count("GET", "/v1/"), asked + 1);
    }

    /// A patient remote waits out its first skip and asks again; the next
    /// skip is one, as is any too long to wait for.
    #[test]
    fn a_patient_remote_waits_out_one_skip() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, b, inputs) = forty(dir.path(), Duration::from_millis(100));
        fake.with(|s| s.mute = 0..1);
        let remote = b.remote().unwrap();
        let patient = remote.patiently();
        b.prefetch(Kind::Feature, &inputs);
        assert_eq!(b.stats().entries, 40);
        assert_eq!(fake.count("POST", "/v1/has"), 2);
        drop(patient);
        // Dead for good: asked, waited for, asked again, and left.
        let e = tempfile::tempdir().unwrap();
        let (fake, b, inputs) = forty(e.path(), Duration::from_millis(100));
        fake.with(|s| s.mute = 0..usize::MAX);
        let remote = b.remote().unwrap();
        let patient = remote.patiently();
        b.prefetch(Kind::Feature, &inputs);
        assert_eq!(b.stats().entries, 0);
        assert_eq!(fake.count("POST", "/v1/has"), 2);
        drop(patient);
        // An hour's skip isn't waited for, nor a refused token's.
        for (token, mute) in [(remote::fake::READ, 0..usize::MAX), ("nobody's", 0..0)] {
            let o = remote::Options {
                backoff: NEVER,
                ..remote::tests::options(&fake, Some(token))
            };
            let r = Arc::new(remote::Remote::new(o));
            fake.with(|s| s.mute = mute);
            let _patient = r.patiently();
            let key = b.key(Kind::Feature, &inputs[0]);
            assert_eq!(r.get(Kind::Feature, &key), remote::Answer::Skipped);
            assert!(!r.may_ask());
        }
    }

    #[test]
    fn a_release_is_keyed_by_its_versions_and_commit_alone() {
        let a = released_identity("0.7.0", "0.7.0", "0.7.0", "0123456789ab");
        assert_eq!(
            a,
            released_identity("0.7.0", "0.7.0", "0.7.0", "0123456789ab"),
            "nothing of the machine, target or executable"
        );
        assert_ne!(
            a,
            released_identity("0.7.0", "0.7.0", "0.7.0", "0123456789ac")
        );
        assert_ne!(
            a,
            released_identity("0.7.1", "0.7.0", "0.7.0", "0123456789ab")
        );
        assert_ne!(
            released_identity("0.7.0", "0.7.0", "0.7.0", "1"),
            released_identity("0.7.0", "0.7.0", "0.7.01", ""),
            "pieces can't run together"
        );
        // Two caches of one release on two machines share keys.
        let dir = tempfile::tempdir().unwrap();
        let shared = Identity {
            bytes: a,
            shared: true,
        };
        let x = Disk::open_as(dir.path().join("x"), shared);
        let y = Disk::open_as(dir.path().join("y"), shared);
        assert_eq!(x.key(Kind::Feature, b"in"), y.key(Kind::Feature, b"in"));
        assert!(x.identity().shared);
        assert!(!disk(dir.path()).identity().shared);
    }

    #[test]
    fn only_a_stamped_version_from_a_given_commit_is_a_release() {
        assert!(is_release("0.7.0", "0123456789ab", true));
        assert!(is_release("0.7.0-pre.1", "0123456789ab", true));
        assert!(!is_release("0.0.0", "0123456789ab", true), "the repo's");
        assert!(
            !is_release("0.0.0-dev", "0123456789ab", true),
            "a dry run's"
        );
        assert!(
            !is_release("0.7.0", "0123456789ab", false),
            "read from a checkout"
        );
        assert!(!is_release("0.7.0", "unknown", true));
        assert!(!is_release("0.7.0", "", true));
        // Tests build development binaries.
        assert!(!build_identity().unwrap().shared || std::env::var_os(IDENTITY_VAR).is_some());
    }

    #[test]
    fn identities_read_from_hex() {
        let hex = "00ff".repeat(16);
        let b = parse_hex32(&hex).unwrap();
        assert_eq!(b[0], 0);
        assert_eq!(b[1], 255);
        assert_eq!(parse_hex32(&hex.to_uppercase()), Some(b));
        assert_eq!(parse_hex32(&hex[..62]), None);
        assert_eq!(parse_hex32(&format!("{}zz", &hex[..62])), None);
    }

    #[test]
    fn the_folder_follows_the_variable() {
        // Read only: the variable is set for the whole test process by
        // nothing else here.
        if std::env::var_os(CACHE_DIR_VAR).is_none() {
            let d = cache_dir().unwrap();
            assert!(d.ends_with("ryucad") || d.ends_with("cache"), "{d:?}");
        }
        assert!(build_identity().is_some());
    }
}
