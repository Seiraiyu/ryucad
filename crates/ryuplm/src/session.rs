//! A catalogue held in memory between requests: its tracked files by
//! stamp, and the catalogue read from them, read again only when a file
//! changed.

use crate::catalogue::MANIFEST;
use crate::error::{Code, Error, Result};
use crate::load::Catalogue;
use ryu_session::fresh::{Files, Fresh, Stamps};
use std::path::{Path, PathBuf};

/// What a kept rollup was built for: the generation and `within`.
type RollupKey = (u64, Vec<String>);

pub struct Session {
    root: PathBuf,
    catalogue: Catalogue,
    /// The tracked files by stamp and, in a daemon, the file events
    /// that narrow their checks (ryucad 34.A).
    fresh: Fresh,
    /// The release branch as read, by its refs' key (ryueda's `Session::pdm`).
    pub pdm: Option<(String, ryupdm::history::Releases)>,
    /// The release branch as ECOs read it, by its tip's key.
    pub eco_history: Option<(String, std::sync::Arc<crate::eco_history::History>)>,
    /// Implemented ECOs' approvals, by the refs' key (plan 4.B).
    pub eco_approvals: Option<(String, std::sync::Arc<crate::eco_approvals::Judgements>)>,
    /// Set by [`Session::opened_now`]: the next refresh is skipped, since
    /// opening has just read every file (at 100,000 items a second scan
    /// costs as much as the answer).
    just_opened: bool,
    /// Counts catalogue loads: what was derived from the catalogue (the
    /// listing) is good while it stands. Hashing every file for
    /// [`Session::revision`] would cost more than a list window.
    generation: u64,
    /// The item list as last built ([`crate::listing`]), and how many
    /// were built.
    listing: Option<crate::listing::Listing>,
    /// The working files' rollup and what it was built for (generation,
    /// `within`): lists read it (plan 7.A, decision 10).
    rollup: Option<(RollupKey, std::sync::Arc<crate::rollup::Rollup>)>,
    /// How many rollups this session has walked: tests tell a kept or
    /// skipped rollup from a new one.
    rollups: u64,
    listings: u64,
    /// The catalogue's findings by pass, for this generation: judged once,
    /// then kept up to date by the session's own writes (#1310).
    judged: Option<crate::judged::Judged>,
    /// What the last write changed, when the session took it in without
    /// reading every file: the generation it moved from, the items it
    /// wrote, and the items whose findings moved. The listing updates
    /// those rows rather than building again.
    last_write: Option<Written>,
    /// Changes the last write's check found that it didn't make (where
    /// events come late, macOS): the daemon records them as external.
    outside: Vec<(String, &'static str)>,
    /// [`Session::revisions`] as last computed, by generation: a
    /// subscribed window has it asked after every request and every poll,
    /// and at 100,000 items it hashes every file (about 80 ms).
    revisions: std::sync::Mutex<Held>,
}

/// What [`Session::revision`] and [`Session::revisions`] last computed, for
/// generation `generation`: each file's BLAKE3 and the revisions. A write
/// the session takes in updates them for the files it wrote (#1310).
#[derive(Default)]
struct Held {
    generation: u64,
    digests: Option<Digests>,
    revisions: Option<Revisions>,
}

/// What a write the session took in changed ([`Session::wrote`]).
#[derive(Clone, Debug)]
pub struct Written {
    /// The generation before the write.
    pub from: u64,
    /// The items whose files it wrote (created, changed or deleted).
    pub items: std::collections::BTreeSet<crate::id::Id>,
    /// The items (`details.item`) whose findings moved.
    pub judged: std::collections::BTreeSet<String>,
}

/// Every item's and document's revision, and `catalogue`'s.
pub type Revisions = std::sync::Arc<std::collections::BTreeMap<String, serde_json::Value>>;

pub fn path_of(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s))
}

/// The files a catalogue's session tracks: the root files, every item
/// file one shard below `items/`, every release record. Nothing at all
/// without a manifest.
pub fn tracked(root: &Path) -> Vec<(String, std::fs::Metadata)> {
    listing(
        root,
        |p| std::fs::metadata(p).ok().filter(|m| m.is_file()),
        |e| {
            let m = std::fs::symlink_metadata(e.path()).ok()?;
            m.is_file().then_some(m)
        },
    )
}

/// [`tracked`]'s paths alone: each file's kind taken from its directory
/// entry, so no file is `stat`ed beyond the root files (#1044's
/// where-used, which reads other checkouts once).
pub fn tracked_paths(root: &Path) -> Vec<String> {
    listing(
        root,
        |p| {
            std::fs::metadata(p)
                .ok()
                .filter(|m| m.is_file())
                .map(|_| ())
        },
        |e| e.file_type().ok().filter(|t| t.is_file()).map(|_| ()),
    )
    .into_iter()
    .map(|(rel, ())| rel)
    .collect()
}

/// A catalogue's tracked files, read once with no stamps, and the
/// catalogue read from them: for a caller that reads another checkout and
/// drops it (where-used), which a session's freshness would only cost.
/// What [`Session::open`] gives as `files()` and `catalogue()`.
pub fn read_once(root: &Path) -> Result<(Files, Catalogue)> {
    let paths = tracked_paths(root);
    // Read on up to eight threads, gathered in order, as the listing is.
    let per = paths.len().div_ceil(8).max(1);
    let read: Vec<(String, std::io::Result<Vec<u8>>)> = std::thread::scope(|s| {
        let handles: Vec<_> = paths
            .chunks(per)
            .map(|c| {
                s.spawn(move || {
                    c.iter()
                        .map(|rel| (rel.clone(), std::fs::read(path_of(root, rel))))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("a reading thread doesn't panic"))
            .collect()
    });
    let mut files = Files::new();
    for (rel, r) in read {
        match r {
            Ok(b) => {
                files.insert(rel, b.into());
            }
            // Gone since it was listed: as a session's scan would.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io(&path_of(root, &rel), &e)),
        }
    }
    if !files.contains_key(MANIFEST) {
        return Err(Error::new(
            Code::ProjectNotFound,
            format!("{} has no {MANIFEST}", root.display()),
        )
        .with("path", root));
    }
    let catalogue = Catalogue::load(&files)?;
    Ok((files, catalogue))
}

/// The tracked files under `root`: `root_file` for the root files (a
/// path), `entry` for every file a folder lists.
fn listing<T: Send>(
    root: &Path,
    root_file: impl Fn(&Path) -> Option<T>,
    entry: impl Fn(&std::fs::DirEntry) -> Option<T> + Sync,
) -> Vec<(String, T)> {
    let meta = |rel: &str| root_file(&path_of(root, rel));
    if meta(MANIFEST).is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for f in crate::pdm::ROOT_FILES {
        if let Some(m) = meta(f) {
            out.push((f.to_owned(), m));
        }
    }
    let dirs = |rel: &str| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(path_of(root, rel))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let files = |rel: &str| -> Vec<(String, T)> {
        let mut v: Vec<(String, T)> = std::fs::read_dir(path_of(root, rel))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if crate::source::is_temporary(&name) {
                    return None;
                }
                let m = entry(&e)?;
                Some((format!("{rel}/{name}"), m))
            })
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    };
    for top in [crate::ids::ITEMS, ryupdm::RELEASES] {
        // Files directly under items/ are tracked too, so a misplaced one
        // is reported, not missed.
        out.extend(files(top));
        // Each shard listed on its own thread, gathered in order: 100,000
        // items' metadata took most of a second one folder at a time.
        let shards: Vec<String> = dirs(top)
            .into_iter()
            .map(|d| format!("{top}/{d}"))
            .collect();
        let per = shards.len().div_ceil(8).max(1);
        let listed: Vec<Vec<(String, T)>> = std::thread::scope(|s| {
            let handles: Vec<_> = shards
                .chunks(per)
                .map(|c| {
                    let files = &files;
                    s.spawn(move || c.iter().flat_map(|d| files(d)).collect::<Vec<_>>())
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("a listing thread doesn't panic"))
                .collect()
        });
        out.extend(listed.into_iter().flatten());
    }
    // Documents (design 937): files directly under documents/ and at each
    // shard (records, and misplaced files, reported), then each document's
    // folder of bytes, one level below its shard. Listed on threads by
    // shard, as items are.
    let docs = crate::ids::DOCUMENTS;
    out.extend(files(docs));
    let shards: Vec<String> = dirs(docs)
        .into_iter()
        .map(|d| format!("{docs}/{d}"))
        .collect();
    let per = shards.len().div_ceil(8).max(1);
    let listed: Vec<Vec<(String, T)>> = std::thread::scope(|s| {
        let handles: Vec<_> = shards
            .chunks(per)
            .map(|c| {
                let (files, dirs) = (&files, &dirs);
                s.spawn(move || {
                    let mut v = Vec::new();
                    for shard in c {
                        v.extend(files(shard));
                        for d in dirs(shard) {
                            v.extend(files(&format!("{shard}/{d}")));
                        }
                    }
                    v
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("a listing thread doesn't panic"))
            .collect()
    });
    out.extend(listed.into_iter().flatten());
    // Mapping files (`imports/<name>.json`): one level, no shards.
    out.extend(files(crate::import::IMPORTS));
    // ECO files (design 1027): one level, no shards. Anything below a
    // folder of changes/ is listed too, so a misplaced file is reported.
    out.extend(files(crate::ids::CHANGES));
    for d in dirs(crate::ids::CHANGES) {
        out.extend(files(&format!("{}/{d}", crate::ids::CHANGES)));
    }
    out
}

fn listed(root: &Path) -> Vec<(PathBuf, std::fs::Metadata)> {
    tracked(root)
        .into_iter()
        .map(|(rel, m)| (path_of(root, &rel), m))
        .collect()
}

/// Whether `rel` has the shape of a file [`tracked`] lists (given a
/// manifest): a root file; any file directly under `items/`,
/// `releases/`, `documents/`, `imports/` or `changes/`; any file one
/// folder below `items/`, `releases/`, `documents/` or `changes/`; any file two folders below
/// `documents/` (a document's bytes). Misplaced files are tracked so
/// that `check` reports them. A `write_atomic` temporary (`.<name>.tmp`)
/// is never tracked.
pub fn tracks(rel: &str) -> bool {
    use crate::ids::{CHANGES, DOCUMENTS, ITEMS};
    use crate::import::IMPORTS;
    use ryupdm::RELEASES;
    let p: Vec<&str> = rel.split('/').collect();
    if p.iter().any(|s| s.is_empty()) {
        return false;
    }
    // A write's temporary is never a catalogue's file (#1279).
    if p.last().is_some_and(|n| crate::source::is_temporary(n)) {
        return false;
    }
    match p.as_slice() {
        [f] => crate::pdm::ROOT_FILES.contains(f),
        [t, _] => [ITEMS, RELEASES, DOCUMENTS, IMPORTS, CHANGES].contains(t),
        [t, _, _] => [ITEMS, RELEASES, DOCUMENTS, CHANGES].contains(t),
        [t, _, _, _] => *t == DOCUMENTS,
        _ => false,
    }
}

/// What a catalogue's session tracks, for the daemon's file events
/// (ryucad 34.A): [`tracked`]'s files, [`tracks`]'s shapes, and events
/// kept for the root files (read through their links) and anything
/// under the catalogue's folders.
impl ryu_session::fresh::Tracked for crate::Plm {
    const NAME: &'static str = crate::catalogue::NAME;
    const ROOT_FILES: &'static [&'static str] = &crate::pdm::ROOT_FILES;

    fn listed(root: &Path) -> Result<Vec<(PathBuf, std::fs::Metadata)>> {
        Ok(listed(root))
    }

    fn tracks(rel: &str) -> bool {
        tracks(rel)
    }

    fn keep(rel: &str) -> bool {
        let first = rel.split('/').next().unwrap_or_default();
        crate::pdm::ROOT_FILES.contains(&rel) || crate::pdm::FOLDERS.contains(&first)
    }
}

fn load(root: &Path, stamps: &Stamps) -> Result<Catalogue> {
    let files = stamps.snapshot();
    if !files.contains_key(MANIFEST) {
        return Err(Error::new(
            Code::ProjectNotFound,
            format!("{} has no {MANIFEST}", root.display()),
        )
        .with("path", root));
    }
    Catalogue::load(&*files)
}

impl Session {
    pub fn open(root: &Path) -> Result<Session> {
        let fresh = Fresh::open::<crate::Plm>(root)?;
        let catalogue = load(root, fresh.stamps())?;
        Ok(Session {
            root: root.to_path_buf(),
            catalogue,
            fresh,
            pdm: None,
            eco_history: None,
            eco_approvals: None,
            just_opened: false,
            generation: 0,
            listing: None,
            rollup: None,
            rollups: 0,
            listings: 0,
            judged: None,
            last_write: None,
            outside: Vec::new(),
            revisions: std::sync::Mutex::new(Held::default()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn catalogue(&self) -> &Catalogue {
        &self.catalogue
    }

    /// Marks a session opened for the request about to be answered: its
    /// files were read just now, so that request's refresh is skipped.
    pub fn opened_now(&mut self) {
        self.just_opened = true;
    }

    /// The session, watching its folder for file events with its markers
    /// in `markers` (outside the catalogue): a daemon's (ryucad 34.A).
    /// Each request then checks only the files events name, and every
    /// file every [`ryu_session::fresh::RESCAN`]. `RYUPLM_NO_WATCH`, or a
    /// folder that can't be watched, checks every file on every request.
    pub fn with_watch(mut self, markers: &Path) -> Session {
        self.fresh
            .watch::<crate::Plm>(markers, ryu_session::fresh::RESCAN);
        self
    }

    /// The session with `watch`, or why it has none.
    #[cfg(test)]
    pub(crate) fn watched(
        mut self,
        watch: std::result::Result<ryu_session::fresh::Watch, String>,
    ) -> Session {
        self.fresh
            .set_watch::<crate::Plm>(watch, ryu_session::fresh::RESCAN);
        self
    }

    /// The watch's counts, for `daemon status`; `None` in process.
    pub fn watch_status(&self) -> Option<serde_json::Value> {
        self.fresh.status()
    }

    pub fn refresh_changes(&mut self) -> Result<Vec<(String, &'static str)>> {
        if std::mem::take(&mut self.just_opened) {
            return Ok(Vec::new());
        }
        let changes = self.fresh.check::<crate::Plm>(false)?;
        if !changes.is_empty() {
            let loaded = load(&self.root, self.fresh.stamps());
            self.catalogue = self.fresh.loaded(loaded, &changes)?;
            self.generation += 1;
            self.judged = None;
            self.last_write = None;
        }
        Ok(changes)
    }

    /// The catalogue's findings by pass, judged now if this generation
    /// hasn't been: what a write compares with and the list counts.
    pub fn judged(&mut self) -> &crate::judged::Judged {
        if self.judged.is_none() {
            let files = self.files();
            self.judged = Some(crate::judged::Judged::of(
                &*files,
                &self.catalogue,
                &Default::default(),
            ));
        }
        self.judged.as_ref().expect("judged just now")
    }

    /// Writes of item files applied to the catalogue in memory, and
    /// judged by what they reach (#1310): the findings' update, the
    /// errors it adds, and what puts the catalogue back. `None`, changing
    /// nothing, when a write reaches anything but an item file.
    pub fn judge_write(
        &mut self,
        writes: &[(String, Option<String>)],
    ) -> Option<(
        crate::judged::Update,
        Vec<crate::fault::Fault>,
        crate::load::Undo,
    )> {
        self.judged();
        let undo = self.catalogue.apply_writes(writes)?;
        let files = self.files();
        let j = self.judged.as_ref().expect("judged just now");
        let u = j.after(&*files, &undo.items, &self.catalogue);
        let added = j.added_errors(&u);
        Some((u, added, undo))
    }

    /// Puts the catalogue back as it was before [`Session::judge_write`].
    pub fn undo_write(&mut self, undo: crate::load::Undo) {
        self.catalogue.undo(undo);
    }

    /// The findings, when this generation has been judged.
    pub fn judged_now(&self) -> Option<&crate::judged::Judged> {
        self.judged.as_ref()
    }

    /// The changes from outside the last write's check took in, once.
    pub fn take_outside(&mut self) -> Vec<(String, &'static str)> {
        std::mem::take(&mut self.outside)
    }

    /// What the last write changed, when the session took it in without
    /// reading every file ([`Written`]).
    pub fn last_write(&self) -> Option<&Written> {
        self.last_write.as_ref()
    }

    /// Takes in the files at `written` that the session just wrote. When
    /// `update` is given (the item files' findings, the catalogue already
    /// written in memory by [`Session::judge_write`]) and nothing else
    /// changed, the session keeps them rather than reading every file
    /// again (#1310); anything else, it reads the catalogue again as
    /// [`Session::reload`] does.
    pub fn wrote(
        &mut self,
        written: &[String],
        update: Option<(
            crate::judged::Update,
            std::collections::BTreeSet<crate::id::Id>,
        )>,
    ) -> Result<()> {
        let changes = self.fresh.adopt::<crate::Plm>(written, false)?;
        // A set (#2070): `written.contains` per change was quadratic in a
        // first import's 100,000 files.
        let wrote_here: std::collections::HashSet<&str> =
            written.iter().map(String::as_str).collect();
        self.outside = changes
            .iter()
            .filter(|(p, _)| !wrote_here.contains(p.as_str()))
            .cloned()
            .collect();
        let ours = self.outside.is_empty();
        match update {
            Some((update, items)) if ours && self.judged.is_some() => {
                let from = self.generation;
                let judged = self.judged.as_mut().expect("checked above").apply(update);
                self.generation += 1;
                self.revisions_after(from, written);
                self.last_write = Some(Written {
                    from,
                    items,
                    judged,
                });
                Ok(())
            }
            None if changes.is_empty() => Ok(()),
            _ => {
                let loaded = load(&self.root, self.fresh.stamps());
                if loaded.is_err() {
                    // The next check tells them.
                    self.outside.clear();
                }
                self.catalogue = self.fresh.loaded(loaded, &changes)?;
                self.generation += 1;
                self.judged = None;
                self.last_write = None;
                Ok(())
            }
        }
    }

    /// How many times the catalogue has been read again since opening.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The rollup for the working files, kept per (generation, `within`):
    /// lists and the window read it (decision 10 of plan 7.A); `check`,
    /// `show` and `diff` compute their own.
    pub fn rollup(&mut self, within: &[String]) -> std::sync::Arc<crate::rollup::Rollup> {
        let key = (self.generation(), within.to_vec());
        if let Some((k, r)) = &self.rollup
            && *k == key
        {
            return r.clone();
        }
        let mut reps = crate::bom::disk(self, within);
        let others = crate::numbers::others(self.root(), &crate::check::elsewhere(within));
        let r = {
            let world = crate::rollup::World::load(self.catalogue(), &others);
            std::sync::Arc::new(crate::rollup::of(
                &world,
                &mut reps,
                &crate::reps::At::Working,
            ))
        };
        self.rollup = Some((key, r.clone()));
        self.rollups += 1;
        r
    }

    /// How many rollups this session has walked.
    pub fn rollups_built(&self) -> u64 {
        self.rollups
    }

    /// The listing held, taken out, and how many have been built.
    pub fn take_listing(&mut self) -> (Option<crate::listing::Listing>, u64) {
        (self.listing.take(), self.listings)
    }

    pub fn keep_listing(&mut self, listing: crate::listing::Listing) {
        self.listings = self.listings.max(listing.built());
        self.listing = Some(listing);
    }

    pub fn reload(&mut self) -> Result<()> {
        self.refresh_changes().map(drop)
    }

    /// Reads the catalogue again from the files as they are, every one
    /// checked, though none changed: a write taken back left the session
    /// holding what it would have made. Gives what changed, what the
    /// writes' own checks found included.
    pub(crate) fn reread(&mut self) -> Result<Vec<(String, &'static str)>> {
        let mut told = self.take_outside();
        let changes = self.fresh.check_all::<crate::Plm>()?;
        let loaded = load(&self.root, self.fresh.stamps());
        self.catalogue = self.fresh.loaded(loaded, &changes)?;
        self.generation += 1;
        self.judged = None;
        self.last_write = None;
        told.retain(|(p, _)| changes.iter().all(|(q, _)| p != q));
        told.extend(changes);
        Ok(told)
    }

    pub fn snapshot(&self) -> Files {
        Files::clone(&self.fresh.stamps().snapshot())
    }

    pub fn files(&self) -> std::sync::Arc<Files> {
        self.fresh.stamps().snapshot()
    }

    /// The catalogue's revision, 32 hex digits: BLAKE3 over each folder's
    /// path and hash, each folder's over its files' paths and BLAKE3s
    /// (`ryuplm.catalogue.2`, #1310). What `--expect` guards on
    /// catalogue-wide writes. Kept per generation and moved on by the
    /// session's own writes, which hash only their folders again. A
    /// document's bytes are hashed once per allocation on threads
    /// ([`crate::digest`], design 937).
    pub fn revision(&self) -> String {
        let mut held = self.held();
        self.digests(&mut held).revision()
    }

    /// What was computed for this generation; anything older is dropped.
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        let mut held = self.revisions.lock().unwrap_or_else(|e| e.into_inner());
        if held.generation != self.generation {
            *held = Held {
                generation: self.generation,
                ..Held::default()
            };
        }
        held
    }

    /// Every file's BLAKE3, computed now if this generation has none.
    fn digests<'a>(&self, held: &'a mut Held) -> &'a mut Digests {
        held.digests
            .get_or_insert_with(|| Digests::of(&self.files()))
    }

    /// Item `id`'s revision: BLAKE3 over its file's bytes, 32 hex digits.
    pub fn item_revision(&self, id: &crate::id::Id) -> Option<String> {
        let b = self.files().get(&crate::ids::item_path(id)).cloned()?;
        let mut h = blake3::Hasher::new();
        h.update(b"ryuplm.item.1");
        h.update(&b);
        Some(h.finalize().to_hex()[..32].to_owned())
    }

    /// Document `id`'s revision: BLAKE3 over its record's bytes, 32 hex
    /// digits. The record names the bytes by hash, so it is the whole.
    pub fn document_revision(&self, id: &crate::id::Id) -> Option<String> {
        let b = self.files().get(&crate::ids::document_path(id)).cloned()?;
        let mut h = blake3::Hasher::new();
        h.update(b"ryuplm.document.1");
        h.update(&b);
        Some(h.finalize().to_hex()[..32].to_owned())
    }

    /// ECO `id`'s revision: BLAKE3 over its file's bytes, 32 hex digits.
    pub fn eco_revision(&self, id: &crate::id::Id) -> Option<String> {
        let b = self.files().get(&crate::ids::eco_path(id)).cloned()?;
        let mut h = blake3::Hasher::new();
        h.update(b"ryuplm.eco.1");
        h.update(&b);
        Some(h.finalize().to_hex()[..32].to_owned())
    }

    /// Every item's revision, and `catalogue`'s: what `project.changed`
    /// tells subscribers.
    pub fn revisions(&self) -> Revisions {
        let mut held = self.held();
        if let Some(r) = &held.revisions {
            return std::sync::Arc::clone(r);
        }
        let mut r = self.compute_revisions();
        r.insert(
            "catalogue".into(),
            self.digests(&mut held).revision().into(),
        );
        let r = std::sync::Arc::new(r);
        held.revisions = Some(std::sync::Arc::clone(&r));
        r
    }

    /// What generation `from` computed, moved on to this one by the files
    /// at `written` alone: their digests, their items', documents' and
    /// ECOs' revisions, and the catalogue's.
    fn revisions_after(&self, from: u64, written: &[String]) {
        let mut held = self.revisions.lock().unwrap_or_else(|e| e.into_inner());
        if held.generation != from {
            return;
        }
        held.generation = self.generation;
        let Some(digests) = held.digests.as_mut() else {
            held.revisions = None;
            return;
        };
        let files = self.files();
        for p in written {
            digests.set(p, files.get(p).map(|b| file_digest(p, b)));
        }
        let catalogue = digests.revision();
        let Some(r) = held.revisions.take() else {
            return;
        };
        let mut r = std::sync::Arc::try_unwrap(r).unwrap_or_else(|r| (*r).clone());
        for p in written {
            // As `compute_revisions`: what the catalogue holds, so a file
            // that doesn't read has no revision.
            let c = &self.catalogue;
            let (key, rev) = if let Some(id) = crate::ids::item_of(p) {
                let r = c.items.contains_key(&id).then(|| self.item_revision(&id));
                (format!("item/{id}"), r.flatten())
            } else if let Some(id) = crate::ids::document_of(p) {
                let r = c
                    .documents
                    .contains_key(&id)
                    .then(|| self.document_revision(&id));
                (format!("document/{id}"), r.flatten())
            } else if let Some(id) = crate::ids::eco_of(p) {
                let r = c.ecos.contains_key(&id).then(|| self.eco_revision(&id));
                (format!("eco/{id}"), r.flatten())
            } else {
                continue;
            };
            match rev {
                Some(v) => r.insert(key, v.into()),
                None => r.remove(&key),
            };
        }
        r.insert("catalogue".into(), catalogue.into());
        held.revisions = Some(std::sync::Arc::new(r));
    }

    fn compute_revisions(&self) -> std::collections::BTreeMap<String, serde_json::Value> {
        let mut out: std::collections::BTreeMap<String, serde_json::Value> = self
            .catalogue
            .items
            .keys()
            .filter_map(|id| Some((format!("item/{id}"), self.item_revision(id)?.into())))
            .collect();
        out.extend(
            self.catalogue.documents.keys().filter_map(|id| {
                Some((format!("document/{id}"), self.document_revision(id)?.into()))
            }),
        );
        out.extend(
            self.catalogue
                .ecos
                .keys()
                .filter_map(|id| Some((format!("eco/{id}"), self.eco_revision(id)?.into()))),
        );
        out
    }
}

/// A file's BLAKE3: a document's bytes through [`crate::digest`], which
/// hashes each allocation once.
fn file_digest(path: &str, b: &std::sync::Arc<[u8]>) -> blake3::Hash {
    if crate::ids::bytes_of(path).is_some() {
        blake3::Hash::from_hex(crate::digest::of(b)).expect("a digest is BLAKE3 hex")
    } else {
        blake3::hash(b)
    }
}

/// Every file's BLAKE3 by folder, each folder's hashed over its files':
/// what the catalogue's revision is taken over, so a write moves it on by
/// hashing its own folders again, not every file (#1310).
#[derive(Default)]
struct Digests {
    folders: std::collections::BTreeMap<String, Folder>,
}

#[derive(Default)]
struct Folder {
    hash: Option<blake3::Hash>,
    files: std::collections::BTreeMap<String, blake3::Hash>,
}

/// The folder a file is in, `""` at the top.
fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// BLAKE3 over each entry's length-prefixed key and its 32-byte value.
fn hash_over<'a>(
    tag: &[u8],
    entries: impl Iterator<Item = (&'a String, blake3::Hash)>,
) -> blake3::Hash {
    let mut h = blake3::Hasher::new();
    h.update(tag);
    for (k, d) in entries {
        h.update(&(k.len() as u64).to_le_bytes());
        h.update(k.as_bytes());
        h.update(d.as_bytes());
    }
    h.finalize()
}

impl Folder {
    fn hashed(&mut self) -> blake3::Hash {
        *self.hash.get_or_insert_with(|| {
            hash_over(b"ryuplm.folder.1", self.files.iter().map(|(p, d)| (p, *d)))
        })
    }
}

impl Digests {
    fn of(files: &Files) -> Digests {
        // Documents' bytes hashed on threads first, as `crate::digest`
        // keeps them: each `file_digest` below then finds its own.
        let bulky: Vec<std::sync::Arc<[u8]>> = files
            .iter()
            .filter(|(p, _)| crate::ids::bytes_of(p).is_some())
            .map(|(_, b)| b.clone())
            .collect();
        crate::digest::all(&bulky);
        let mut d = Digests::default();
        for (p, b) in files.iter() {
            d.set(p, Some(file_digest(p, b)));
        }
        d
    }

    /// File `path`'s digest now, `None` when it's gone.
    fn set(&mut self, path: &str, digest: Option<blake3::Hash>) {
        let folder = folder_of(path);
        match digest {
            Some(h) => {
                let f = self.folders.entry(folder.to_owned()).or_default();
                f.files.insert(path.to_owned(), h);
                f.hash = None;
            }
            None => {
                if let Some(f) = self.folders.get_mut(folder) {
                    f.files.remove(path);
                    f.hash = None;
                    if f.files.is_empty() {
                        self.folders.remove(folder);
                    }
                }
            }
        }
    }

    /// The catalogue's revision: BLAKE3 over each folder's path and hash,
    /// in path order, 32 hex digits.
    fn revision(&mut self) -> String {
        for f in self.folders.values_mut() {
            f.hashed();
        }
        hash_over(
            b"ryuplm.catalogue.2",
            self.folders
                .iter()
                .map(|(p, f)| (p, f.hash.expect("hashed above"))),
        )
        .to_hex()[..32]
            .to_owned()
    }
}

/// Removes `path` and any folders it leaves empty up to `root`, as
/// ryudfm's `session::remove_file`.
pub fn remove_file(root: &Path, path: &Path) -> Result<()> {
    crate::source::remove_file(path)?;
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
    Ok(())
}

/// Every tracked file's bytes now, for undo (ryudfm's `session::current`).
pub fn current(root: &Path) -> Result<Files> {
    tracked(root)
        .into_iter()
        .map(|(rel, _)| {
            let b = std::fs::read(path_of(root, &rel))
                .map_err(|e| Error::io(&path_of(root, &rel), &e))?;
            Ok((rel, std::sync::Arc::from(b)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1310: what a write's own check finds that the write didn't make
    /// is said once, as from outside, and the catalogue read again.
    #[test]
    fn a_writes_check_tells_what_came_from_outside() {
        let (_d, root) = crate::server::tests::catalogue();
        let a = crate::server::tests::create(&root, "100-0001");
        let b = crate::server::tests::create(&root, "100-0002");
        let path = |v: &serde_json::Value| {
            crate::ids::item_path(
                &crate::id::Id::parse(v["item"]["id"].as_str().unwrap(), "item").unwrap(),
            )
        };
        let (pa, pb) = (path(&a), path(&b));
        let mut s = Session::open(&root).unwrap();
        let generation = s.generation();
        let mut ia = crate::item::Item::new("100-0001");
        ia.name = Some("Mine".into());
        crate::source::write_atomic(&root.join(&pa), ia.to_text()).unwrap();
        let mut ib = crate::item::Item::new("100-0002");
        ib.name = Some("Someone else's".into());
        crate::source::write_atomic(&root.join(&pb), ib.to_text()).unwrap();
        s.wrote(std::slice::from_ref(&pa), None).unwrap();
        assert_eq!(s.take_outside(), [(pb.clone(), "modified")]);
        assert!(s.take_outside().is_empty(), "said once");
        assert_eq!(s.generation(), generation + 1);
        let id = crate::id::Id::parse(b["item"]["id"].as_str().unwrap(), "item").unwrap();
        assert_eq!(
            s.catalogue().items[&id].name.as_deref(),
            Some("Someone else's")
        );
    }

    /// #2070: a write of several files tells only the file it didn't
    /// write as from outside.
    #[test]
    fn a_write_of_several_files_tells_only_the_rest_as_outside() {
        let (_d, root) = crate::server::tests::catalogue();
        let path = |v: &serde_json::Value| {
            crate::ids::item_path(
                &crate::id::Id::parse(v["item"]["id"].as_str().unwrap(), "item").unwrap(),
            )
        };
        let paths: Vec<String> = (1..=3)
            .map(|k| path(&crate::server::tests::create(&root, &format!("100-000{k}"))))
            .collect();
        let mut s = Session::open(&root).unwrap();
        for (k, p) in paths.iter().enumerate() {
            let mut i = crate::item::Item::new(&format!("100-000{}", k + 1));
            i.name = Some(format!("Edit {k}"));
            crate::source::write_atomic(&root.join(p), i.to_text()).unwrap();
        }
        s.wrote(&paths[..2], None).unwrap();
        assert_eq!(s.take_outside(), [(paths[2].clone(), "modified")]);
    }

    /// #1310: each write the session takes in leaves the catalogue and
    /// the findings a session opened afresh reads and judges, refused
    /// writes changing nothing.
    #[test]
    fn writes_taken_in_leave_what_a_reload_reads() {
        let (_d, root) = crate::server::tests::catalogue();
        let (files, _) = crate::testing::structure("taken", 120);
        for (p, b) in files {
            if p == crate::catalogue::MANIFEST {
                continue;
            }
            let at = root.join(&p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, b).unwrap();
        }
        let mut s = Session::open(&root).unwrap();
        s.judged();
        let json = |v: Vec<crate::fault::Fault>| -> Vec<serde_json::Value> {
            v.iter().map(crate::fault::Fault::to_json).collect()
        };
        let mut seed = 0xbb67_ae85_84ca_a73bu64;
        let (mut taken, mut refused) = (0, 0);
        for step in 0..60 {
            let cat = s.catalogue().clone();
            let writes = crate::judged::tests::write(&mut seed, &cat);
            let generation = s.generation();
            match crate::write::commit(&mut s, "testing", crate::write::Writes(writes)) {
                Ok(()) if s.last_write().is_some_and(|w| w.from == generation) => taken += 1,
                Ok(()) => {}
                Err(_) => {
                    refused += 1;
                    assert_eq!(s.generation(), generation, "step {step}: refused");
                }
            }
            let mut fresh = Session::open(&root).unwrap();
            assert_eq!(
                format!("{:?}", s.catalogue()),
                format!("{:?}", fresh.catalogue()),
                "step {step}: the catalogue"
            );
            assert_eq!(
                json(s.judged().faults()),
                json(fresh.judged().faults()),
                "step {step}: the findings"
            );
        }
        assert!(
            taken > 15 && refused > 5,
            "{taken} taken in, {refused} refused"
        );
    }

    /// #1310: revisions moved on by each write the session takes in are
    /// the ones a session opened afresh computes.
    #[test]
    fn revisions_kept_through_writes_are_the_ones_computed() {
        let (_d, root) = crate::server::tests::catalogue();
        let (files, _) = crate::testing::structure("revisions", 120);
        for (p, b) in files {
            if p == crate::catalogue::MANIFEST {
                continue;
            }
            let at = root.join(&p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, b).unwrap();
        }
        let mut s = Session::open(&root).unwrap();
        s.revisions();
        let mut seed = 0x6a09_e667_f3bc_c908u64;
        let mut kept = 0;
        for step in 0..60 {
            let cat = s.catalogue().clone();
            let writes = crate::judged::tests::write(&mut seed, &cat);
            let generation = s.generation();
            let _ = crate::write::commit(&mut s, "testing", crate::write::Writes(writes));
            // A write the session took in moves the revisions on.
            if s.last_write().is_some_and(|w| w.from == generation) {
                let held = s.revisions.lock().unwrap();
                assert!(
                    held.generation == s.generation() && held.revisions.is_some(),
                    "step {step}: computed again"
                );
                kept += 1;
            }
            let fresh = Session::open(&root).unwrap();
            assert_eq!(*s.revisions(), *fresh.revisions(), "step {step}");
            assert_eq!(s.revision(), fresh.revision(), "step {step}");
        }
        assert!(kept > 10, "kept through {kept} of 60 writes");
    }

    #[test]
    fn ecos_are_tracked() {
        let d = tempfile::tempdir().unwrap();
        crate::server::init(d.path(), None).unwrap();
        std::fs::create_dir_all(d.path().join("changes")).unwrap();
        std::fs::write(d.path().join("changes/m8x4c1pk3v9q2.json"), b"{}").unwrap();
        let paths = tracked_paths(d.path());
        assert!(
            paths.contains(&"changes/m8x4c1pk3v9q2.json".to_owned()),
            "{paths:?}"
        );
    }

    /// Every kind of file a catalogue's session lists, misplaced ones
    /// included, beside files it doesn't.
    fn every_kind(root: &Path, outside: &Path) {
        let mut files: Vec<String> = crate::pdm::ROOT_FILES
            .iter()
            .map(|f| f.to_string())
            .collect();
        files.extend(
            [
                "README.md",
                "items/stray.json",
                "items/ab/abcdefghijklm.json",
                "items/ab/notes.txt",
                "items/ab/deep/x.json",
                "releases/r.json",
                "releases/P-1/A.json",
                "releases/P-1/x/y.json",
                "documents/stray.json",
                "documents/cd/cdefghijklmno.json",
                "documents/cd/cdefghijklmno/a.pdf",
                "documents/cd/cdefghijklmno/sub/b.pdf",
                "imports/bom.json",
                "imports/x/y.json",
                "changes/k3v9q2m8x4c1p.json",
                "changes/notes.txt",
                "changes/x/y.json",
                "other/z.json",
            ]
            .map(String::from),
        );
        for f in files {
            let p = path_of(root, &f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "{}").unwrap();
        }
        // Links (#1177's review): a root file through a link is tracked,
        // as `tracked` follows it; one below the root isn't.
        #[cfg(unix)]
        for f in [ryupdm::PDM_CONFIG, "items/ab/link.json"] {
            let target = outside.join(f.replace('/', "-"));
            std::fs::write(&target, "{}").unwrap();
            let p = path_of(root, f);
            let _ = std::fs::remove_file(&p);
            std::os::unix::fs::symlink(&target, &p).unwrap();
        }
        #[cfg(not(unix))]
        let _ = outside;
    }

    #[test]
    fn tracks_and_keep_agree_with_what_a_session_lists() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        every_kind(&root, outside.path());
        // #1279: a write's temporary, mid-write, is neither listed nor
        // tracked.
        let tmp = format!(
            "items/ab/{}",
            ryu_doc::source::temporary_name("abcdefghijklm.json")
        );
        std::fs::create_dir_all(root.join("items/ab")).unwrap();
        std::fs::write(root.join(&tmp), "{").unwrap();
        assert!(!tracks(&tmp), "{tmp}");
        assert_eq!(
            ryu_session::fresh::disagreements::<crate::Plm>(&root).unwrap(),
            Vec::<String>::new()
        );
        let rels: Vec<String> = tracked(&root).into_iter().map(|(r, _)| r).collect();
        for f in [
            "items/ab/notes.txt",
            "documents/cd/cdefghijklmno/a.pdf",
            "imports/bom.json",
        ] {
            assert!(rels.contains(&f.to_owned()), "{f}: {rels:?}");
        }
        #[cfg(unix)]
        assert!(rels.contains(&ryupdm::PDM_CONFIG.to_owned()), "{rels:?}");
        #[cfg(unix)]
        assert!(!rels.contains(&"items/ab/link.json".to_owned()), "{rels:?}");
        let not: Vec<String> = [
            "README.md",
            "items/ab/deep/x.json",
            "imports/x/y.json",
            "other/z.json",
        ]
        .into_iter()
        .map(String::from)
        .chain([tmp.clone()])
        .collect();
        for f in &not {
            assert!(!rels.contains(f), "{f}: {rels:?}");
        }
    }

    #[test]
    fn a_watched_session_checks_only_what_events_name() {
        let (_d, root) = crate::server::tests::catalogue();
        let marks = tempfile::tempdir().unwrap();
        let mut s = Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m"));
        // The watch started: every file once, then only what events name.
        assert!(s.refresh_changes().unwrap().is_empty());
        assert!(s.refresh_changes().unwrap().is_empty());
        let attrs = root.join(".gitattributes");
        let mut text = std::fs::read_to_string(&attrs).unwrap();
        text.push_str("# written outside\n");
        std::fs::write(&attrs, text).unwrap();
        assert_eq!(
            s.refresh_changes().unwrap(),
            [(".gitattributes".to_owned(), "modified")]
        );
        let w = s.watch_status().unwrap();
        assert_eq!(w["watching"], true, "{w}");
        assert_eq!(w["full_checks"], 1, "{w}");
        assert_eq!(w["narrowed_checks"], 2, "{w}");
    }

    /// #2661: while the manifest is cut short every check is refused, not
    /// the first alone, and what changed is told once it reads again.
    #[test]
    fn a_manifest_cut_short_is_refused_until_it_reads() {
        let (_d, root) = crate::server::tests::catalogue();
        let mut s = Session::open(&root).unwrap();
        let manifest = root.join(MANIFEST);
        let whole = std::fs::read_to_string(&manifest).unwrap();
        let attributes = root.join(".gitattributes");
        std::fs::write(&manifest, &whole[..whole.len() / 2]).unwrap();
        std::fs::write(&attributes, "# written outside\n").unwrap();
        for _ in 0..3 {
            let e = s.refresh_changes().unwrap_err();
            assert_eq!(e.code, Code::InvalidJson, "{e}");
        }
        std::fs::write(&manifest, whole).unwrap();
        let changed = s.refresh_changes().unwrap();
        assert!(
            changed.contains(&(".gitattributes".to_owned(), "modified")),
            "{changed:?}"
        );
        assert!(s.refresh_changes().unwrap().is_empty());

        // So for what a write's own check couldn't load.
        let whole = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(&manifest, &whole[..whole.len() / 2]).unwrap();
        let wrote = [".gitattributes".to_owned()];
        s.wrote(&wrote, None).unwrap_err();
        assert!(s.take_outside().is_empty());
        for _ in 0..2 {
            s.refresh_changes().unwrap_err();
        }
        std::fs::write(&manifest, whole).unwrap();
        s.refresh_changes().unwrap();
    }

    #[test]
    fn a_session_that_cant_watch_checks_every_file_and_says_why() {
        let (_d, root) = crate::server::tests::catalogue();
        let mut s = Session::open(&root)
            .unwrap()
            .watched(Err("off for the test".into()));
        std::fs::write(root.join(".gitattributes"), "# replaced\n").unwrap();
        assert_eq!(
            s.refresh_changes().unwrap(),
            [(".gitattributes".to_owned(), "modified")]
        );
        let w = s.watch_status().unwrap();
        assert_eq!(w["watching"], false, "{w}");
        assert_eq!(w["unavailable"], "off for the test", "{w}");
        assert!(Session::open(&root).unwrap().watch_status().is_none());
    }

    /// #1177's review: a manifest reached through a link, the link then
    /// replaced by an identical one (as `git checkout` does). Events name
    /// it, and the watched check reads it through the link as a full check
    /// would, rather than calling it deleted.
    #[cfg(unix)]
    #[test]
    fn a_linked_manifest_replaced_is_read_through_its_link() {
        let (_d, root) = crate::server::tests::catalogue();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("ryuplm.json");
        std::fs::copy(root.join(MANIFEST), &target).unwrap();
        std::fs::remove_file(root.join(MANIFEST)).unwrap();
        std::os::unix::fs::symlink(&target, root.join(MANIFEST)).unwrap();
        let marks = tempfile::tempdir().unwrap();
        let mut s = Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m"));
        assert!(s.refresh_changes().unwrap().is_empty());
        std::fs::remove_file(root.join(MANIFEST)).unwrap();
        std::os::unix::fs::symlink(&target, root.join(MANIFEST)).unwrap();
        assert!(s.refresh_changes().unwrap().is_empty());
        assert!(s.files().contains_key(MANIFEST));
        let w = s.watch_status().unwrap();
        assert_eq!(w["narrowed_checks"], 1, "{w}");
    }
}
