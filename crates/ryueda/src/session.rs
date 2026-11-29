//! A loaded project, kept fresh against the files. Before every request
//! the session checks each file it depends on (the manifest, this
//! project's library, and each alias's library project), as ryucad's
//! does, and loads the project again when any changed. It keeps every
//! file's bytes, so the activity log's snapshots cost no reading.

use crate::error::{Code, Error, Result};
use crate::project::{MANIFEST, Manifest, Project, resolve};
use ryu_session::fresh::{Files, Stamps};
use std::path::{Path, PathBuf};

/// How many revisions a session keeps read, most recently used first.
pub const REVISIONS: usize = 4;

/// How many scenes a session keeps drawn (plan 3.B), most recently used
/// first.
pub const SCENES: usize = 8;

/// How many revisions' laid-out blocks a session keeps (plan 13.A), most
/// recently used first: as many as [`REVISIONS`].
pub const LAID: usize = REVISIONS;

/// A revision's block as it lays out ([`crate::compare::lay_then`]).
pub type LaidThen = std::sync::Arc<Result<Option<crate::schem::Laid>>>;

pub struct Session {
    root: PathBuf,
    project: Project,
    stamps: Stamps,
    /// What a long request's lock-free work made, taken by its answer.
    pub(crate) prepared: Option<Result<serde_json::Value>>,
    /// This machine's catalogues, opened once and kept while their
    /// indexes stand.
    catalogues: Option<crate::parts::Catalogues>,
    /// The last [`REVISIONS`] revisions read ([`Session::at`]), by what
    /// they read, most recently used first.
    pub(crate) revisions: Vec<(String, std::sync::Arc<Project>)>,
    /// The last `merge.status` answer, by the key it was read at
    /// ([`crate::validate::key`]).
    pub(crate) merge_status: Option<(String, serde_json::Value)>,
    /// The last [`SCENES`] scenes drawn, by their ask and the revisions
    /// they were drawn from, most recently used first.
    pub(crate) scenes: Vec<(String, std::sync::Arc<String>)>,
    /// The last [`LAID`] revision lay-outs, by the revision's key, the
    /// block and the layer, most recently used first.
    pub(crate) laid: Vec<(String, LaidThen)>,
    /// The release branch as last read and the refs it was read at
    /// ([`crate::pdm::history`]): read again only when they move.
    pub(crate) pdm: Option<(String, ryupdm::history::Releases)>,
    /// Resolves the manifest's pins (design 629): [`crate::pin::Pins`],
    /// which keeps what it read by commit.
    pub(crate) pins: Box<dyn crate::pin::Resolve + Send>,
    /// The refs the pinned libraries' release branches were read at
    /// ([`pins_key`]): when they move, the project is read again.
    pins_key: String,
    /// What a long request's lock-free fetches got
    /// ([`crate::libdeps::prepare`]), taken by its answer.
    pub(crate) fetched: Option<crate::libdeps::Prefetched>,
    /// The last [`BOARDS`] boards' kept states (ryueda 7.E), most recently
    /// used first, each with the key ([`Session::board_key`]) it was last
    /// carried to.
    pub(crate) lives: Vec<(crate::id::Id, String, crate::board::live::Live)>,
    /// The last [`NETLISTS`] designs flattened from the working files,
    /// most recently used first: dropped whenever the project is read
    /// again ([`Session::set_project`]).
    netlists: Vec<(crate::id::Id, std::sync::Arc<crate::netlist::Netlist>)>,
    /// A daemon's file events (ryueda 7.E): each request checks only the
    /// files they name, and every file every [`ryu_session::fresh::RESCAN`].
    watching: Option<Watching>,
}

/// Whether the manifest names a library read from a folder, which the
/// watch can't see: beside the project (`../lib`), outside its folder; or
/// inside it (`vendor/lib`), under no folder [`Tracked`]'s `keep` takes.
/// A session checks every file while it has one (ryucad 34.B, Q1380;
/// before, only `..` paths counted, and a library inside was seen by the
/// rescan alone).
///
/// [`Tracked`]: ryu_session::fresh::Tracked
fn reads_outside(m: &Manifest) -> bool {
    m.libraries.values().any(|a| a.url.is_none())
}

/// Turns a daemon's file events off: every request checks every file.
pub const NO_WATCH_VAR: &str = "RYUEDA_NO_WATCH";

struct Watching {
    watch: std::result::Result<ryu_session::fresh::Watch, String>,
    last_full: std::time::Instant,
    every: std::time::Duration,
    stats: ryu_session::fresh::WatchStats,
}

/// The tracked files at or under `rel` (relative, with `/`): `rel` itself
/// when [`tracks`] takes it, or every file under it that `tracks` takes,
/// following links as [`Project::tracked`] does.
fn listed_at(root: &Path, rel: &str) -> Vec<(PathBuf, std::fs::Metadata)> {
    let path = path_of(root, rel);
    let Ok(meta) = std::fs::metadata(&path) else {
        return Vec::new();
    };
    if meta.is_file() {
        return if tracks(rel) {
            vec![(path, meta)]
        } else {
            Vec::new()
        };
    }
    let mut out = Vec::new();
    let mut stack = vec![(path, rel.to_owned())];
    while let Some((dir, at)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if at.is_empty() {
                name
            } else {
                format!("{at}/{name}")
            };
            let Ok(m) = std::fs::metadata(e.path()) else {
                continue;
            };
            if m.is_dir() {
                stack.push((e.path(), rel));
            } else if tracks(&rel) {
                out.push((e.path(), m));
            }
        }
    }
    out
}

/// Whether `rel` has the shape of a file [`Project::tracked`] lists in
/// the project's own folder: a root file; a file directly in `designs/`,
/// `rails/`, `classes/`, `presets/`, `properties/` or `library/`, or a
/// block's or board's name that is a file; a file one folder below
/// `releases/`, `blocks/`, `boards/` or `library/`; a file two folders
/// below `blocks/` or `boards/`. Misplaced files (`boards/b/notes.json`)
/// are tracked, as the listing has them, though Git's layout
/// ([`crate::git::project_file`]) rejects them. A library's files beside
/// the project (`../lib/...`) are not: they are outside the watch.
pub fn tracks(rel: &str) -> bool {
    use crate::board::{BOARDS, preset::PRESETS};
    use crate::conn::{BLOCKS, CLASSES, DESIGNS, RAILS};
    use crate::library::DIR as LIBRARY;
    use crate::pdm::{PROPERTIES, RELEASES};
    let p: Vec<&str> = rel.split('/').collect();
    if p.iter().any(|s| s.is_empty() || *s == "..") {
        return false;
    }
    match p.as_slice() {
        [f] => crate::project::ROOT_FILES.contains(f),
        [d, _] => [
            DESIGNS, RAILS, CLASSES, PRESETS, PROPERTIES, LIBRARY, BLOCKS, BOARDS,
        ]
        .contains(d),
        [d, _, _] => [RELEASES, BLOCKS, BOARDS, LIBRARY].contains(d),
        [d, _, _, _] => [BLOCKS, BOARDS].contains(d),
        _ => false,
    }
}

/// What a project's session tracks, for the daemon's file events (ryucad
/// 34.B): [`Project::tracked`]'s files, [`tracks`]'s shapes, events kept
/// for the root files and anything under the project's folders, and
/// [`listed_at`], which follows links as the listing does.
impl ryu_session::fresh::Tracked for crate::Eda {
    const NAME: &'static str = <crate::Eda as ryu_session::Product>::NAME;

    fn listed(root: &Path) -> Result<Vec<(PathBuf, std::fs::Metadata)>> {
        Ok(listed(root))
    }

    fn tracks(rel: &str) -> bool {
        tracks(rel)
    }

    fn keep(rel: &str) -> bool {
        let first = rel.split('/').next().unwrap_or_default();
        crate::project::ROOT_FILES.contains(&rel)
            || crate::git::FOLDERS.contains(&first)
            || first == crate::board::preset::PRESETS
    }

    fn listed_at(root: &Path, rel: &str) -> Result<Vec<(PathBuf, std::fs::Metadata)>> {
        Ok(listed_at(root, rel))
    }
}

/// How many designs' working netlists a session keeps (#976).
pub const NETLISTS: usize = 4;

/// How many boards' kept states a session keeps.
const BOARDS: usize = 4;

/// The refs every same-repository pinned library's release branch is
/// read at, joined: when they move, a label may have become official or
/// obsolete, and the project is read again. Empty, without opening the
/// repository, for a project that pins nothing in it.
fn pins_key(root: &Path, m: &Manifest) -> String {
    let mut pinned = m
        .libraries
        .values()
        .filter(|a| a.url.is_none() && !a.labels.is_empty())
        .peekable();
    if pinned.peek().is_none() {
        return String::new();
    }
    let Ok(repo) = ryu_git::repo::repo::<crate::Eda>(root) else {
        return String::new();
    };
    let mut out = String::new();
    for a in pinned {
        let lib = path_of(root, &a.path);
        if let Ok(c) =
            ryupdm::config::Config::read_in(&crate::source::Folder(&lib), crate::pdm::NAME)
            && let Ok(k) = ryupdm::release::refs_key(repo.gix(), &c)
        {
            out.push_str(&k);
        }
        out.push('\n');
    }
    out
}

/// `rel` (relative to the project, with `/`) as a path under `root`.
pub fn path_of(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s))
}

/// Every file the project's state depends on, with its metadata, as
/// paths under `root` (an alias's files by way of `..`).
fn listed(root: &Path) -> Vec<(PathBuf, std::fs::Metadata)> {
    Project::tracked(root)
        .into_iter()
        .map(|(rel, m)| (path_of(root, &rel), m))
        .collect()
}

impl Session {
    /// The scene kept under `key`, now the most recently used.
    pub(crate) fn scene(&mut self, key: &str) -> Option<std::sync::Arc<String>> {
        let i = self.scenes.iter().position(|(k, _)| k == key)?;
        let hit = self.scenes.remove(i);
        let text = hit.1.clone();
        self.scenes.insert(0, hit);
        Some(text)
    }

    /// Keeps a scene drawn under `key`, forgetting the least recently
    /// used past [`SCENES`].
    pub(crate) fn keep_scene(&mut self, key: String, text: std::sync::Arc<String>) {
        self.scenes.insert(0, (key, text));
        self.scenes.truncate(SCENES);
    }

    /// Loads the project at `root`.
    pub fn open(root: &Path) -> Result<Session> {
        Session::open_with_pins(root, Box::new(crate::pin::Pins::default()))
    }

    /// Loads the project at `root`, its pins resolved by `pins`.
    pub(crate) fn open_with_pins(
        root: &Path,
        pins: Box<dyn crate::pin::Resolve + Send>,
    ) -> Result<Session> {
        let mut stamps = Stamps::default();
        stamps.scan(root, listed(root))?;
        let project = load(root, &stamps, &*pins)?;
        let pins_key = pins_key(root, &project.manifest);
        Ok(Session {
            root: root.to_path_buf(),
            project,
            stamps,
            prepared: None,
            catalogues: None,
            revisions: Vec::new(),
            merge_status: None,
            scenes: Vec::new(),
            laid: Vec::new(),
            pdm: None,
            pins,
            pins_key,
            fetched: None,
            lives: Vec::new(),
            netlists: Vec::new(),
            watching: None,
        })
    }

    /// What a board's shapes and check are kept by: the board's, the
    /// project's, its libraries' and its blocks' revisions.
    fn board_key(&self, board: &crate::id::Id) -> Result<String> {
        let p = &self.project;
        let b = p.boards.get(board).ok_or_else(|| {
            Error::new(Code::BoardNotFound, format!("there is no board {board}"))
                .with("board", board)
        })?;
        let mut h = blake3::Hasher::new();
        h.update(b"ryueda.board-shapes.1");
        crate::design::piece(&mut h, board.as_str().as_bytes());
        crate::design::piece(&mut h, b.revision.as_bytes());
        for (k, v) in crate::server::revisions(p) {
            if k == "project" || k.starts_with("lib/") || k.starts_with("block/") {
                crate::design::piece(&mut h, k.as_bytes());
                crate::design::piece(&mut h, v.to_string().as_bytes());
            }
        }
        Ok(h.finalize().to_hex().to_string())
    }

    /// The board's check: its kept state ([`crate::board::live::Live`])
    /// carried to the board's, the project's, its libraries' and its
    /// blocks' revisions, or built when the session keeps none.
    pub fn board_check(
        &mut self,
        board: &crate::id::Id,
    ) -> Result<std::sync::Arc<crate::board::drc::BoardCheck>> {
        let key = self.board_key(board)?;
        let p = &self.project;
        let b = &p.boards[board];
        if let Some(i) = self.lives.iter().position(|(id, _, _)| id == board) {
            // Taken out first: an update that fails leaves no state kept.
            let mut hit = self.lives.remove(i);
            if hit.1 != key {
                let _s = crate::profile::stage("live_update");
                hit.2.update(p, b)?;
                hit.1 = key;
            }
            let c = hit.2.check().clone();
            self.lives.insert(0, hit);
            return Ok(c);
        }
        let _s = crate::profile::stage("live_build");
        let live = crate::board::live::Live::build(p, b)?;
        let c = live.check().clone();
        self.lives.insert(0, (board.clone(), key, live));
        self.lives.truncate(BOARDS);
        Ok(c)
    }

    /// The board's shapes, as its check has them; a board that can't be
    /// checked (a design that doesn't flatten) has them built, uncached,
    /// so their own error is what the caller sees.
    pub fn board_shapes(
        &mut self,
        board: &crate::id::Id,
    ) -> Result<std::sync::Arc<crate::board::shapes::BoardShapes>> {
        match self.board_check(board) {
            Ok(c) => Ok(c.shapes.clone()),
            Err(_) => {
                let p = &self.project;
                let b = p.boards.get(board).ok_or_else(|| {
                    Error::new(Code::BoardNotFound, format!("there is no board {board}"))
                        .with("board", board)
                })?;
                Ok(std::sync::Arc::new(crate::board::shapes::build(p, b)?))
            }
        }
    }

    /// [`Session::at`], with the key it is kept by.
    pub fn at_keyed(&mut self, rev: &str) -> Result<(String, String, std::sync::Arc<Project>)> {
        let (commit, key) = crate::git::key(&self.root, rev)?;
        if let Some(i) = self.revisions.iter().position(|(k, _)| *k == key) {
            let hit = self.revisions.remove(i);
            let p = hit.1.clone();
            self.revisions.insert(0, hit);
            return Ok((commit, key, p));
        }
        let r = crate::git::revision(&self.root, &commit)?;
        let p = std::sync::Arc::new(Project::load_from(
            &self.root,
            &r.files,
            &r.aliases,
            &*self.pins,
        )?);
        self.revisions.insert(0, (key.clone(), p.clone()));
        self.revisions.truncate(REVISIONS);
        Ok((commit, key, p))
    }

    /// The project as `rev` has it, and the commit it names: one of the
    /// last [`REVISIONS`] read, kept by what they read (the project's tree
    /// and its aliases'), else read from Git's objects. Never the disk.
    pub fn at(&mut self, rev: &str) -> Result<(String, std::sync::Arc<Project>)> {
        self.at_keyed(rev).map(|(c, _, p)| (c, p))
    }

    /// Block `b` of the revision `key` names (`then`, from
    /// [`Session::at_keyed`]) laid out with `layer`'s designators: kept,
    /// else laid out and kept, forgetting the least recently used past
    /// [`LAID`].
    pub fn laid_at(
        &mut self,
        key: &str,
        then: &Project,
        b: &crate::id::Id,
        layer: Option<&crate::schem::Layer>,
    ) -> LaidThen {
        let k = format!(
            "{key}\u{0}{b}\u{0}{}",
            layer.map_or_else(String::new, |l| format!("{}/{:?}", l.design, l.path))
        );
        if let Some(i) = self.laid.iter().position(|(x, _)| *x == k) {
            let hit = self.laid.remove(i);
            let l = hit.1.clone();
            self.laid.insert(0, hit);
            return l;
        }
        let l = std::sync::Arc::new(crate::compare::lay_then(then, b, layer));
        self.laid.insert(0, (k, l.clone()));
        self.laid.truncate(LAID);
        l
    }

    /// The files `rev` holds, as a session holds them, and its commit:
    /// what `diff` compares. Never the disk.
    pub fn files_at(&self, rev: &str) -> Result<(String, Files)> {
        let r = crate::git::revision(&self.root, rev)?;
        Ok((r.commit, r.files))
    }

    /// This machine's catalogues as of now: those opened before, unless
    /// synced again since.
    pub fn catalogues(&mut self) -> Result<crate::parts::Catalogues> {
        let now = crate::parts::now();
        let c = match &self.catalogues {
            Some(c) => c.refreshed(now),
            None => crate::parts::Catalogues::here()?,
        };
        self.catalogues = Some(c.clone());
        Ok(c)
    }

    /// A hash of every file the project's state depends on, as last read.
    pub fn digest(&self) -> String {
        self.stamps.digest()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// Design `design`'s netlist as the working files have it, flattened
    /// once per reading of the project (#976).
    pub fn netlist(
        &mut self,
        design: &crate::id::Id,
    ) -> Result<std::sync::Arc<crate::netlist::Netlist>> {
        if let Some(i) = self.netlists.iter().position(|(d, _)| d == design) {
            let hit = self.netlists.remove(i);
            let n = hit.1.clone();
            self.netlists.insert(0, hit);
            return Ok(n);
        }
        let n = std::sync::Arc::new(crate::netlist::flatten(&self.project, design)?);
        self.netlists.insert(0, (design.clone(), n.clone()));
        self.netlists.truncate(NETLISTS);
        Ok(n)
    }

    /// The project read again: what was derived from the old one goes.
    /// The session, watching its folder for file events with its markers
    /// in `markers` (outside the project): a daemon's. A folder that can't
    /// be watched is checked whole on every request, and so is a project
    /// while it reads a library outside its folder, which the watch can't
    /// see.
    pub fn with_watch(mut self, markers: &Path) -> Session {
        let watch = if std::env::var_os(NO_WATCH_VAR).is_some() {
            Err(format!("{NO_WATCH_VAR} is set"))
        } else {
            ryu_session::fresh::Watch::start(&self.root, markers, crate::git::project_file)
        };
        if let Err(why) = &watch {
            eprintln!(
                "ryueda: watch_unavailable: can't watch {} ({why}); checking every file on every request",
                self.root.display()
            );
        }
        self.watching = Some(Watching {
            watch,
            last_full: std::time::Instant::now(),
            every: ryu_session::fresh::RESCAN,
            stats: ryu_session::fresh::WatchStats::default(),
        });
        self
    }

    /// The files whose stamps moved: those file events named when the
    /// session watches (every file when they can't say, and every
    /// [`ryu_session::fresh::RESCAN`]), else every file.
    fn scan(&mut self) -> Result<Vec<(String, &'static str)>> {
        let root = self.root.clone();
        // A library outside the folder: its files are only seen by a full
        // check.
        let outside = reads_outside(&self.project.manifest);
        let Some(Watching {
            watch: Ok(watch),
            last_full,
            every,
            stats,
        }) = &mut self.watching
        else {
            let _ = ryu_doc::source::take_written(std::slice::from_ref(&root));
            return self.stamps.scan(&root, listed(&root));
        };
        if outside {
            // The events are drained, but every file is checked.
            let _ = watch.changes();
            return self.stamps.scan(&root, listed(&root));
        }
        let named = match watch.changes() {
            ryu_session::fresh::Changes::All(why) => {
                stats.full += 1;
                stats.last_full = Some(why);
                *last_full = std::time::Instant::now();
                return self.stamps.scan(&root, listed(&root));
            }
            ryu_session::fresh::Changes::Paths(p) => p,
        };
        stats.narrowed += 1;
        let mut files = Vec::new();
        let mut under = Vec::new();
        for rel in &named {
            files.extend(listed_at(&root, rel));
            under.push(path_of(&root, rel));
        }
        let mut changes = self.stamps.scan_under(&root, files, &under)?;
        if last_full.elapsed() >= *every {
            *last_full = std::time::Instant::now();
            stats.full += 1;
            stats.last_full = Some("the time came to check every file");
            let missed = self.stamps.scan(&root, listed(&root))?;
            if !missed.is_empty() {
                if stats.missed == 0 {
                    eprintln!(
                        "ryueda: file events missed {} change(s) in {}, first {}; a full check found them",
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

    fn set_project(&mut self, project: Project) {
        self.project = project;
        self.netlists.clear();
    }

    /// Brings the session up to date with the files, returning those that
    /// changed (relative, with `/`) and how.
    pub fn refresh_changes(&mut self) -> Result<Vec<(String, &'static str)>> {
        let changes = self.scan()?;
        if !changes.is_empty() {
            self.set_project(load(&self.root, &self.stamps, &*self.pins)?);
            self.pins_key = pins_key(&self.root, &self.project.manifest);
        } else {
            let key = pins_key(&self.root, &self.project.manifest);
            if key != self.pins_key {
                self.set_project(load(&self.root, &self.stamps, &*self.pins)?);
                self.pins_key = key;
            }
        }
        Ok(changes)
    }

    /// Reads the project again over the same files: what resolves its
    /// pins may have changed (a fetch into the dependency cache).
    pub(crate) fn reload_pins(&mut self) -> Result<()> {
        self.set_project(load(&self.root, &self.stamps, &*self.pins)?);
        self.pins_key = pins_key(&self.root, &self.project.manifest);
        Ok(())
    }

    /// Takes in what this session just wrote.
    pub fn reload(&mut self) -> Result<()> {
        self.refresh_changes().map(drop)
    }

    /// Takes in the files this session just wrote at `written`, as
    /// `project`: the project already read over them in memory. Reads it
    /// again only if anything else changed too.
    pub fn adopt(&mut self, project: Project, written: &[String]) -> Result<()> {
        // Watched, only the files written are stamped: anything else that
        // changed meanwhile is named by its events at the next request.
        let outside = reads_outside(&self.project.manifest) || reads_outside(&project.manifest);
        let changes = if !outside && matches!(&self.watching, Some(Watching { watch: Ok(_), .. })) {
            let files: Vec<_> = written
                .iter()
                .flat_map(|w| listed_at(&self.root, w))
                .collect();
            let under: Vec<PathBuf> = written.iter().map(|w| path_of(&self.root, w)).collect();
            self.stamps.scan_under(&self.root, files, &under)?
        } else {
            self.stamps.scan(&self.root, listed(&self.root))?
        };
        if changes.iter().all(|(p, _)| written.contains(p)) {
            self.set_project(project);
        } else {
            self.set_project(load(&self.root, &self.stamps, &*self.pins)?);
        }
        self.pins_key = pins_key(&self.root, &self.project.manifest);
        Ok(())
    }

    /// `ryueda.lock` as the working files hold it, if it reads.
    pub fn lock(&self) -> Option<ryu_doc::lock::Lock> {
        self.files()
            .get(crate::project::LOCK)
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|t| crate::canonical::parse(t).ok())
            .and_then(|v| ryu_doc::lock::Lock::from_json_as(&v, crate::project::LOCK_KIND).ok())
    }

    /// Every file the project's state depends on, as last read.
    pub fn snapshot(&self) -> Files {
        Files::clone(&self.stamps.snapshot())
    }

    /// [`Self::snapshot`], shared: a pointer, where the caller only reads
    /// it (a write's files before and after, for the activity log).
    pub fn files(&self) -> std::sync::Arc<Files> {
        self.stamps.snapshot()
    }
}

/// The project from the stamps' bytes, its aliases resolved on disk.
fn load(root: &Path, stamps: &Stamps, pins: &dyn crate::pin::Resolve) -> Result<Project> {
    let files = stamps.snapshot();
    let bytes = files.get(MANIFEST).ok_or_else(|| {
        Error::new(
            Code::ProjectNotFound,
            format!("{} has no {MANIFEST}", root.display()),
        )
        .with("path", root)
    })?;
    let aliases = resolve(root, &Manifest::read(bytes)?);
    Project::load_from(root, &files, &aliases, pins)
}

/// Every file the project's state depends on, read now: what undo checks
/// a revert against.
pub fn current(root: &Path) -> Result<Files> {
    listed(root)
        .into_iter()
        .map(|(path, _)| {
            let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, &e))?;
            Ok((crate::source::relative(root, &path), bytes.into()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// A watched session (ryueda 7.E) sees what changed on disk from its
    /// file events, and takes in its own writes, as a session checking
    /// every file does.
    #[test]
    fn a_watched_session_sees_outside_edits_and_its_own_writes() {
        let (dir, _) = crate::netlist::tests::project(&[]);
        let root = dir.path().join("board");
        let marks = tempfile::tempdir().unwrap();
        let mut s = Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m"));
        assert!(
            matches!(&s.watching, Some(Watching { watch: Ok(_), .. })),
            "watching"
        );
        // The first request checks every file: the watch just started.
        s.refresh_changes().unwrap();
        let rail = std::fs::read_dir(root.join("rails"))
            .unwrap()
            .flatten()
            .next()
            .unwrap()
            .path();
        let rel = format!("rails/{}", rail.file_name().unwrap().to_string_lossy());
        let text = std::fs::read_to_string(&rail).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["name"] = serde_json::json!("Renamed");
        std::fs::write(&rail, crate::canonical::to_string(&v)).unwrap();
        let changes = s.refresh_changes().unwrap();
        assert_eq!(changes, vec![(rel.clone(), "modified")]);
        assert!(s.refresh_changes().unwrap().is_empty(), "nothing more");
        // A write of its own, taken in: the next request finds nothing new.
        let w = crate::write::Writes(vec![(rel.clone(), Some(text.clone()))]);
        crate::write::commit(&mut s, "a rail", w).unwrap();
        assert!(s.refresh_changes().unwrap().is_empty(), "its own write");
        assert_eq!(std::fs::read_to_string(&rail).unwrap(), text);
    }

    #[test]
    fn a_designs_netlist_is_kept_until_the_project_is_read_again() {
        let (dir, p) = crate::netlist::tests::project(&[]);
        let design = crate::netlist::one_design(&p, None).unwrap();
        let root = dir.path().join("board");
        let mut s = Session::open(&root).unwrap();
        let a = s.netlist(&design).unwrap();
        let b = s.netlist(&design).unwrap();
        assert!(std::sync::Arc::ptr_eq(&a, &b), "flattened once");
        s.reload_pins().unwrap();
        let c = s.netlist(&design).unwrap();
        assert!(
            !std::sync::Arc::ptr_eq(&a, &c),
            "flattened again once the project is read again"
        );
        assert_eq!(a.occurrences.len(), c.occurrences.len());
    }

    #[test]
    fn a_boards_check_is_kept_until_a_revision_moves() {
        let (dir, p) = crate::netlist::tests::project(&[]);
        let design = crate::netlist::one_design(&p, None).unwrap().to_string();
        let root = dir.path().join("board");
        let mut s = Session::open(&root).unwrap();
        crate::board::cmd::create(
            &mut s,
            "B",
            &design,
            Some(&["30".into(), "20".into()]),
            None,
            None,
            None,
            Some("b"),
            None,
        )
        .unwrap();
        let id = crate::id::Id::parse("b", "board").unwrap();
        let a = s.board_check(&id).unwrap();
        let b = s.board_check(&id).unwrap();
        assert!(std::sync::Arc::ptr_eq(&a, &b), "kept");
        crate::board::cmd::edit(&mut s, "b", Some("C"), None, None, None, None, None).unwrap();
        // --layers and --stackup together (the protocol allows it; the
        // CLI's flags conflict) are refused, not one quietly winning.
        let both = serde_json::json!({"layers": []});
        let e = crate::board::cmd::edit(&mut s, "b", None, None, None, Some(4), Some(&both), None)
            .unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidParam);
        let c = s.board_check(&id).unwrap();
        assert!(
            !std::sync::Arc::ptr_eq(&a, &c),
            "built again after the board moved"
        );
    }

    #[test]
    fn a_session_resolves_pins_and_sees_a_new_official_label() {
        let (d, board) = crate::pin::tests::released_library_and_board();
        let mut s = Session::open(&board).unwrap();
        let key = (
            String::from("passives"),
            crate::id::Id::parse("r_100k", "c").unwrap(),
        );
        assert!(
            s.project().pinned[&key].is_ok(),
            "{:?}",
            s.project().pinned[&key]
        );
        assert!(!s.project().pinned[&key].as_ref().unwrap().obsolete);
        // Obsolete A on the library's release branch: no file the session
        // watches changes, and the next request sees it.
        crate::pin::tests::obsolete(d.path(), "lib", "r_100k", "A");
        s.refresh_changes().unwrap();
        assert!(s.project().pinned[&key].as_ref().unwrap().obsolete);
    }
    use super::*;
    use crate::project::ProjectKind;
    use crate::project::tests::{library_in, manifest};

    #[test]
    fn a_revisions_lay_out_is_kept() {
        use crate::git::tests::git;
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        git(dir.path(), &["init", "-q"]);
        manifest(&board, ProjectKind::Design, &[]);
        crate::project::tests::design_in(&board);
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "c0"]);
        let mut s = Session::open(&board).unwrap();
        let (commit, key, then) = s.at_keyed("HEAD").unwrap();
        assert_eq!(commit.len(), 40);
        let b = crate::id::Id::parse("top", "block").unwrap();
        let one = s.laid_at(&key, &then, &b, None);
        assert!(matches!(&*one, Ok(Some(_))), "top lays out at HEAD");
        let two = s.laid_at(&key, &then, &b, None);
        assert!(std::sync::Arc::ptr_eq(&one, &two), "laid out once");
        assert_eq!(s.laid.len(), 1);
        // A block the revision hasn't: kept as none.
        let none = crate::id::Id::parse("nope", "block").unwrap();
        assert!(matches!(&*s.laid_at(&key, &then, &none, None), Ok(None)));
    }

    #[test]
    fn revisions_are_read_once_and_kept_four_at_a_time() {
        use crate::git::tests::git;
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        git(dir.path(), &["init", "-q"]);
        manifest(&board, ProjectKind::Design, &[]);
        crate::project::tests::design_in(&board);
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "c0"]);
        for i in 1..=5 {
            std::fs::write(
                board.join("rails/x.json"),
                format!("{{\"kind\": \"x{i}\"}}\n"),
            )
            .unwrap();
            git(dir.path(), &["add", "."]);
            git(dir.path(), &["commit", "-q", "-m", &format!("c{i}")]);
        }
        let mut s = Session::open(&board).unwrap();
        let (c0, p0) = s.at("HEAD~5").unwrap();
        let (again, p0b) = s.at(&c0).unwrap();
        assert_eq!(again, c0);
        assert!(std::sync::Arc::ptr_eq(&p0, &p0b), "read once");
        for i in 0..5 {
            s.at(&format!("HEAD~{i}")).unwrap();
        }
        assert_eq!(s.revisions.len(), REVISIONS);
        let (_, p0c) = s.at(&c0).unwrap();
        assert!(!std::sync::Arc::ptr_eq(&p0, &p0c), "the oldest was dropped");
        // A revision never touches the working project.
        assert_eq!(
            s.project().revision,
            Project::load(&board).unwrap().revision
        );
    }

    #[test]
    fn sessions_see_changes_in_aliases_too() {
        let dir = tempfile::tempdir().unwrap();
        let (board, lib) = (dir.path().join("board"), dir.path().join("lib"));
        manifest(&lib, ProjectKind::Library, &[]);
        library_in(&lib);
        manifest(&board, ProjectKind::Design, &[("passives", "../lib")]);
        let mut s = Session::open(&board).unwrap();
        let before = s.project().library("passives").unwrap().revision.clone();
        assert!(s.snapshot().contains_key("../lib/library/symbols/r.json"));
        assert!(s.refresh_changes().unwrap().is_empty());
        std::fs::remove_file(lib.join("library/symbols/r.json")).unwrap();
        let changes = s.refresh_changes().unwrap();
        assert_eq!(
            changes,
            [("../lib/library/symbols/r.json".to_owned(), "deleted")]
        );
        assert_ne!(s.project().library("passives").unwrap().revision, before);
        assert_eq!(current(&board).unwrap(), s.snapshot());
    }

    #[test]
    fn tracks_and_keep_agree_with_what_a_session_lists() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        std::fs::create_dir_all(&board).unwrap();
        manifest(&board, ProjectKind::Design, &[]);
        let board = board.canonicalize().unwrap();
        for rel in [
            ".gitattributes",
            "erc.json",
            "designs/d.json",
            "rails/r.json",
            "classes/c.json",
            "presets/p.json",
            "properties/d.json",
            "releases/d/A.json",
            "blocks/top/block.json",
            "blocks/top/nets/sda.json",
            "blocks/stray",
            "library/standards.json",
            "library/symbols/r.json",
            "boards/b/board.json",
            "boards/b/placements/s1.u1.json",
            "boards/b/notes.json",
            "boards/stray",
            // Not listed.
            "README.md",
            "designs/x/d.json",
            "releases/d.json",
            "library/a/b/c.json",
            "boards/b/a/b/c.json",
            "other/z.json",
        ] {
            let p = path_of(&board, rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
        }
        let style = outside.path().join("style.json");
        std::fs::write(&style, "{}").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&style, board.join(crate::project::STYLE)).unwrap();
        assert_eq!(
            ryu_session::fresh::disagreements::<crate::Eda>(&board).unwrap(),
            Vec::<String>::new()
        );
        let rels: Vec<String> = Project::tracked(&board)
            .into_iter()
            .map(|(r, _)| r)
            .collect();
        for f in ["boards/b/notes.json", "blocks/stray", "presets/p.json"] {
            assert!(rels.contains(&f.to_owned()), "{f}: {rels:?}");
            // What Git's layout rejects, the watch still keeps.
            assert!(<crate::Eda as ryu_session::fresh::Tracked>::keep(f), "{f}");
        }
        for f in [
            "README.md",
            "designs/x/d.json",
            "boards/b/a/b/c.json",
            "other/z.json",
        ] {
            assert!(!rels.contains(&f.to_owned()), "{f}: {rels:?}");
        }
    }

    /// A library read from a folder lies outside what the watch sees,
    /// beside the project (`../lib`) or inside it (`vendor/lib`, under no
    /// folder `keep` takes): the session checks every file while it has
    /// one.
    #[test]
    fn a_library_read_from_a_folder_is_outside_the_watch() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        std::fs::create_dir_all(&board).unwrap();
        let read =
            |board: &Path| Manifest::read(&std::fs::read(board.join(MANIFEST)).unwrap()).unwrap();
        for path in ["../lib", "vendor/lib"] {
            manifest(&board, ProjectKind::Design, &[("passives", path)]);
            assert!(reads_outside(&read(&board)), "{path}");
        }
        manifest(&board, ProjectKind::Design, &[]);
        assert!(!reads_outside(&read(&board)));
    }

    #[test]
    fn sessions_see_blocks_change() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        crate::project::tests::design_in(&board);
        let mut s = Session::open(&board).unwrap();
        let top = crate::design::tests::id("top");
        let before = s.project().conn.blocks[&top].revision.clone();
        std::fs::remove_file(board.join("blocks/top/nets/sda.json")).unwrap();
        let changes = s.refresh_changes().unwrap();
        assert_eq!(
            changes,
            [("blocks/top/nets/sda.json".to_owned(), "deleted")]
        );
        assert_ne!(s.project().conn.blocks[&top].revision, before);
    }
}
