//! A loaded project and its rebuilt parts, kept fresh against the files.
//!
//! The files are the truth. Before every request the session checks each
//! file it depends on: an unchanged size and modification time is trusted
//! unless the time is too recent to be reliable; otherwise the content is
//! read again. A real change reloads only the parts it lies in (all of
//! them when the manifest changed). The session keeps every file's bytes,
//! so the activity log's snapshots cost no reading. Rebuilds are cached by
//! part revision, so only parts whose files changed are rebuilt.
//!
//! A daemon's session watches the folder ([`Session::with_watch`]): file
//! events name what may have changed, and only those paths are checked,
//! with every file checked at the start, when events overflow or fail,
//! and every `daemon.rescan_s` as a safety net. A folder that can't be
//! watched is checked whole on every request, as before.
//!
//! A request may name a Git revision instead of the working files: the
//! session then answers from a frozen session over that revision's files,
//! one of the few it keeps, which starts from the working files' results,
//! so only what differs is rebuilt.

use crate::activity::Files;
use crate::assembly::{Model, Pins, Rebuild, Store};
use crate::doc::assembly::Rev;
use crate::doc::files::{Feature, PartFile};
use crate::doc::id::Id;
use crate::doc::project::{Part, Project};
use crate::error::{Error, Result};
use crate::rebuild::PartResult;
use ryu_session::fresh::{Bytes, Fresh, Stamps, read_dir};
use ryu_session::job::Job;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

mod caches;

pub use caches::Caches;
pub(crate) use caches::Moved;

/// Set, a daemon doesn't watch its folder and checks every file on every
/// request (tests compare both ways; a filesystem whose events lie can be
/// told).
pub const NO_WATCH_VAR: &str = "RYUCAD_NO_WATCH";

/// How many revisions a session keeps loaded beside the working files.
pub const REVISIONS: usize = 4;

pub struct Session {
    project: Project,
    /// The files as last read and, in a daemon, the watch that narrows
    /// their checks (design 192; ryu-session's `Fresh` since ryucad 34.B).
    fresh: Fresh,
    /// Each part's rebuild, and its results by feature keyed by their
    /// inputs' hash, so a rebuild reuses every feature whose inputs haven't
    /// changed; the same for parts read at release labels.
    store: Store,
    /// Parts as release labels have them, loaded from the commit where
    /// each record became official, by part and commit.
    pinned_parts: BTreeMap<(Id, String), Part>,
    /// The dependency cache this session reads other projects' releases
    /// from: `None` until first asked for, then [`crate::deps::cache`]'s
    /// (tests give one of their own).
    deps_cache: Option<ryupdm::deps::Cache>,
    /// A reader over it, keeping its repositories open and each release
    /// branch read once per tip.
    deps_reader: Option<ryupdm::deps::read::Reader>,
    /// Fetches the daemon made without its lock for the request it is
    /// answering ([`crate::deps::prepare`]), taken by that request.
    prefetched: crate::deps::Prefetched,
    /// The catalogue cache's folder: `None` until set (tests), then
    /// [`crate::components::cache::root`].
    components_root: Option<PathBuf>,
    /// A `components.sync` the daemon ran without its lock, taken by the
    /// request.
    synced: Option<Result<Value>>,
    /// What `doctor` found before its request took the lock to answer
    /// ([`crate::doctor::aside`]).
    diagnosed: Option<Result<Value>>,
    /// Which session of this process this is, and how many requests that
    /// write it has taken: see [`Session::mark`].
    number: u64,
    wrote: u64,
    /// Other projects' labels as resolved, by project, part and label,
    /// each with the lock entry it was resolved from: read again when that
    /// entry changes or a fetch moves the cache.
    #[allow(clippy::type_complexity)]
    foreign_pins: BTreeMap<
        (crate::doc::id::ProjectId, Id, String),
        (String, Result<crate::assembly::Pinned>),
    >,
    /// What each name of a feature's body was, by part and feature, from
    /// every build this session has seen: its kind and, for a sweep, where
    /// it came from. Names are only added, so a reference whose name has
    /// gone can still say what it named.
    known: BTreeMap<(Id, Id), BTreeMap<ryukei::name::Name, Known>>,
    /// How many names `known` holds, counted as they are learnt.
    names: u64,
    /// What the session keeps only to answer faster (see [`Caches`]).
    caches: Caches,
    /// A revision's session: its files never change, and it never reads
    /// the disk.
    frozen: bool,
    /// The revisions requests have named, by the project folder's tree,
    /// most recently used first.
    revisions: Vec<(String, Session)>,
    /// Counts the times the files changed: what subscribers were told is
    /// still news while it hasn't moved.
    epoch: u64,
    /// Whether any instance names a release label, as read at an epoch.
    labels: Option<(u64, bool)>,
    /// The project's cycles of assemblies, by the epoch and the pins they
    /// were found from.
    cycles: Option<(u64, String, Arc<crate::assembly::Cycles>)>,
    /// The assembly a batch adds instances and mates to, as its last add
    /// left it (#1931).
    growing: Option<crate::growing::Growing>,
    /// Other worktrees' project files as last read, by their project
    /// folders: what a compare, diff or merge preview with a worktree
    /// reads, checked as this session's own files are.
    worktrees: BTreeMap<PathBuf, Stamps>,
    /// The request being answered's progress and cancel (design 199): no
    /// job between requests. A revision's session takes its owner's when
    /// a request names it ([`Session::at`]).
    job: Job,
    /// The work units each imported body may heal in: the user's
    /// `heal.budget`, read when the session opens and before each request.
    heal_budget: u64,
    /// The work units each direct edit may spend: the user's
    /// `edit.budget`, read when the session opens and before each request.
    edit_budget: u64,
    /// The bytes of the project's files, outside `imports/` and in it, and
    /// the epoch they were counted at: counted again once the files move.
    file_bytes: Option<(u64, (u64, u64))>,
    /// Where this session's writes go (see [`Sink`]).
    sink: Sink,
}

/// How a revision names another worktree's working files:
/// `worktree:<path>`, the path absolute (its work tree or the project
/// folder in it).
pub const WORKTREE: &str = "worktree:";

/// How a revision names an annotation's proposed change:
/// `annotation:<id>`, the working files with its writes laid over them,
/// and those of every open change it stands on not yet applied.
pub const ANNOTATION: &str = "annotation:";

/// How a revision names a person's draft: `draft:<name>`, the working
/// files with the human participant `name`'s open, unapplied proposed
/// changes laid over them in order, exactly as `annotation.propose`
/// runs over them (`annotation::propose::laid`).
pub const DRAFT: &str = "draft:";

/// The path a `worktree:<path>` revision names, if it is one.
pub fn worktree_path(rev: &str) -> Option<&Path> {
    rev.strip_prefix(WORKTREE).map(Path::new)
}

/// Where a session's writes go: the folder, or, for a capture session
/// ([`Session::capturing`]), a record of the files a request would have
/// written, read back by the session as if they were on disk.
#[derive(Clone, Debug, Default)]
enum Sink {
    #[default]
    Disk,
    Capture {
        /// Each file written (`None`: deleted), by relative path.
        writes: BTreeMap<String, Option<Bytes>>,
        /// Written since the last reload.
        pending: Vec<String>,
        /// What it would have solved, while it defers its solves (a
        /// batch's, plan 31.C): `None` when it solves as it goes.
        deferred: Option<crate::mate::Deferred>,
    },
}

/// A number no other session of this process has.
fn next_number() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Session {
    /// Takes a new `heal.budget`. Parts' and models' results are kept by
    /// the files' revisions, which the budget doesn't change, so a new one
    /// lets them all go (features' own results are keyed by it, and those
    /// the default built come back from the caches).
    pub fn set_heal_budget(&mut self, budget: u64) {
        if budget == self.heal_budget {
            return;
        }
        self.heal_budget = budget;
        self.let_results_go();
    }

    /// Takes a new `edit.budget`, as [`Session::set_heal_budget`] takes
    /// its own.
    pub fn set_edit_budget(&mut self, budget: u64) {
        if budget == self.edit_budget {
            return;
        }
        self.edit_budget = budget;
        self.let_results_go();
    }

    /// Lets every part's and model's results go: a budget keys features'
    /// own results, which come back from the caches where they were built
    /// under the same one.
    fn let_results_go(&mut self) {
        self.store.results.clear();
        self.store.verified = Default::default();
        self.store.pinned.clear();
        self.store.models.clear();
        self.store.summaries.clear();
        self.store.holes.clear();
        self.store.joints.clear();
        self.revisions.clear();
        self.caches.changed(Moved::Budget);
    }

    /// Loads the project at `root`.
    pub fn open(root: &Path) -> Result<Session> {
        // Every file is read once, into the stamps, and the project is
        // loaded from what they hold: loading from the folder and then
        // scanning it read the benchmark's 107,500 files twice (#238,
        // where a file costs more to open than on Linux).
        let fresh = if root.join(crate::doc::project::MANIFEST).is_file() {
            Fresh::open::<crate::Cad>(root)?
        } else {
            // No project: the load says so, having read nothing.
            Fresh::frozen(root, Default::default())
        };
        let project = Project::load_par(
            root,
            &Held {
                root,
                stamps: fresh.stamps(),
            },
        )?;
        let s = Session {
            project,
            fresh,
            store: Store::default(),
            pinned_parts: BTreeMap::new(),
            deps_cache: None,
            deps_reader: None,
            prefetched: Default::default(),
            components_root: None,
            synced: None,
            diagnosed: None,
            number: next_number(),
            wrote: 0,
            foreign_pins: BTreeMap::new(),
            known: BTreeMap::new(),
            names: 0,
            caches: Caches::default(),
            frozen: false,
            revisions: Vec::new(),
            epoch: 0,
            labels: None,
            cycles: None,
            growing: None,
            worktrees: BTreeMap::new(),
            file_bytes: None,
            job: Job::default(),
            heal_budget: heal_budget(),
            edit_budget: edit_budget(),
            sink: Sink::Disk,
        };
        Ok(s)
    }

    /// The session, watching its folder for file events, with its markers
    /// in `markers` (outside the project): what a daemon's session does.
    /// A folder that can't be watched is checked whole on every request,
    /// and the reason (`watch_unavailable`) is logged and given in
    /// `daemon status`.
    pub fn with_watch(mut self, markers: &Path) -> Session {
        self.fresh.watch::<crate::Cad>(markers, rescan_every());
        self
    }

    /// The session with `watch`, or why it has none (tests).
    #[cfg(test)]
    pub(crate) fn watched(
        mut self,
        watch: std::result::Result<ryu_session::fresh::Watch, String>,
    ) -> Session {
        self.fresh.set_watch::<crate::Cad>(watch, rescan_every());
        self
    }

    /// The session holding at most `max` bytes of parts' rebuilds and
    /// display meshes between requests (see [`crate::budget`]).
    pub fn with_budget(mut self, max: u64) -> Session {
        self.store.budget.max = max;
        self
    }

    /// A budget of `max` bytes for a session that has none (no daemon's),
    /// until [`Session::hold_everything`]; whether it was given one. Passing
    /// it says nothing: nobody set it.
    pub(crate) fn hold_within(&mut self, max: u64) -> bool {
        if self.store.budget.on() {
            return false;
        }
        self.store.budget.max = max;
        self.store.budget.too_small = true;
        true
    }

    /// Takes [`Session::hold_within`]'s budget away.
    pub(crate) fn hold_everything(&mut self) {
        self.store.budget = Default::default();
    }

    /// Lets go of what the budget doesn't cover, once a request has
    /// answered: past it, the revisions' sessions let go of their parts'
    /// rebuilds first, then this one of its parts', least recently used
    /// first.
    pub fn trim(&mut self) {
        self.store.budget.unpin();
        if !self.store.budget.on() {
            return;
        }
        self.note_fixed();
        let meshes = self.caches.mesh_bytes();
        if self.store.held(&self.project, meshes) > self.store.budget.max {
            for (_, r) in &mut self.revisions {
                let project = &r.project;
                r.store
                    .results
                    .retain(|id, _| !crate::assembly::is_leaf(project, id));
                r.store.caches.clear();
            }
        }
        self.store.trim(&self.project, meshes);
    }

    /// Counts what the session holds besides parts' rebuilds for its
    /// budget (see [`crate::budget::Fixed`]).
    fn note_fixed(&mut self) {
        if !self.store.budget.on() {
            return;
        }
        // Asked before each part a request rebuilds: nothing here walks the
        // parts or the files, but for the files once they change (#2824).
        let (file_bytes, import_bytes) = match self.file_bytes {
            Some((epoch, bytes)) if epoch == self.epoch => bytes,
            _ => {
                let bytes = self
                    .fresh
                    .stamps()
                    .snapshot()
                    .iter()
                    .fold((0, 0), |(f, i), (p, b)| {
                        if p.starts_with("imports/") {
                            (f, i + b.len() as u64)
                        } else {
                            (f + b.len() as u64, i)
                        }
                    });
                self.file_bytes = Some((self.epoch, bytes));
                bytes
            }
        };
        debug_assert_eq!(
            self.names,
            self.known.values().map(|n| n.len() as u64).sum::<u64>(),
            "counted as they were learnt"
        );
        self.store.budget.fixed = crate::budget::Fixed {
            file_bytes,
            import_bytes,
            names: self.names,
            occurrences: self.store.assembly_occurrences(&self.project),
            opened_bytes: crate::import::opened_bytes(),
            verdicts: self.caches.verdicts(),
            file_looks: self.caches.file_styles().looks(),
        };
    }

    /// The budget's state for `daemon status`: its bound, what it holds,
    /// how many parts' rebuilds it has let go, and how many it holds.
    pub fn budget_status(&self) -> Value {
        let held = self.store.held(&self.project, self.caches.mesh_bytes());
        let mut v = self.store.budget.to_json(held);
        v["parts_held"] = json!(
            self.store
                .results
                .keys()
                .filter(|id| crate::assembly::is_leaf(&self.project, id))
                .count()
        );
        v["meshes_bytes"] = json!(self.caches.meshes().bytes());
        v
    }

    /// What `part`'s rebuild was at its revision, if this session built
    /// it: its hash and how many of its features failed.
    pub fn summary(&self, part: &Id) -> Option<(&str, usize)> {
        let rev = &self.project.parts.get(part)?.revision;
        let (key, hash, failed) = self.store.summaries.get(part)?;
        (key.split('+').next() == Some(rev.as_str())).then_some((hash.as_str(), *failed))
    }

    /// The watch's state for `daemon status`, if this session watches.
    pub fn watch_status(&self) -> Option<Value> {
        self.fresh.status()
    }

    /// The session with `disk` beneath its caches: results it doesn't
    /// hold are read from it, and what it builds is written to it.
    pub fn with_disk(mut self, disk: Option<Arc<crate::cache::Disk>>) -> Session {
        self.caches.set_disk(disk.clone());
        self.store.disk = disk;
        self
    }

    /// The disk cache beneath this session's, if any.
    pub fn disk(&self) -> Option<&Arc<crate::cache::Disk>> {
        self.store.disk.as_ref()
    }

    /// A session over `files`, the project as a revision has it, starting
    /// from what `from` has built and learnt.
    fn frozen(from: &Session, files: Files) -> Result<Session> {
        let root = from.root().to_path_buf();
        let project = Project::load_from(&root, &files)?;
        let fresh = Fresh::frozen(&root, files);
        Ok(Session {
            project,
            fresh,
            store: Store {
                results: BTreeMap::new(),
                caches: from.store.caches.clone(),
                pinned: from.store.pinned.clone(),
                pinned_caches: from.store.pinned_caches.clone(),
                disk: from.store.disk.clone(),
                // Keyed by what they were built from, so a revision
                // reuses those its files agree with.
                models: from.store.models.clone(),
                summaries: BTreeMap::new(),
                // Its owner lets its rebuilds go (see `trim`).
                budget: Default::default(),
                verified: Default::default(),
                walked: 0,
                holes: BTreeMap::new(),
                joints: BTreeMap::new(),
            },
            pinned_parts: from.pinned_parts.clone(),
            deps_cache: from.deps_cache.clone(),
            deps_reader: None,
            prefetched: Default::default(),
            components_root: from.components_root.clone(),
            synced: None,
            diagnosed: None,
            number: next_number(),
            wrote: 0,
            foreign_pins: from.foreign_pins.clone(),
            known: from.known.clone(),
            names: from.names,
            caches: from.caches.for_revision(from.store.disk.clone()),
            frozen: true,
            revisions: Vec::new(),
            epoch: 0,
            labels: None,
            cycles: None,
            growing: None,
            worktrees: BTreeMap::new(),
            file_bytes: None,
            job: from.job.clone(),
            heal_budget: from.heal_budget,
            edit_budget: from.edit_budget,
            sink: Sink::Disk,
        })
    }

    /// The session to answer from for `rev`: this one for the working
    /// files (no revision, or `working`), else one over the project as that
    /// Git revision has it, with the commit it names.
    pub fn at(&mut self, rev: Option<&str>) -> Result<(Option<String>, &mut Session)> {
        let Some(rev) = rev.filter(|r| *r != "working") else {
            return Ok((None, self));
        };
        if worktree_path(rev).is_some() {
            return self.at_worktree(rev).map(|s| (None, s));
        }
        if let Some((_, files, stale)) = self.annotation_files(rev)? {
            if !stale.is_empty() {
                self.caches.note_rev_warning(stale_warning(rev, &stale));
            }
            return self.at_files(rev, files);
        }
        if let Some((_, files)) = self.draft_files(rev)? {
            return self.at_files(rev, files);
        }
        let repo = crate::git::repo(self.root())?;
        let (commit, tree) = repo.locate(rev)?;
        if tree.is_empty() {
            return Err(Error::new(
                crate::error::Code::NotFound,
                format!("{rev} has no project at {}", self.root().display()),
            )
            .with("rev", rev)
            .with("commit", &commit));
        }
        let i = match self.revisions.iter().position(|(t, _)| *t == tree) {
            Some(i) => i,
            None => {
                let s = Session::frozen(self, repo.files(&commit)?)?;
                self.revisions.push((tree, s));
                self.revisions.len() - 1
            }
        };
        let mut used = self.revisions.remove(i);
        used.1.job = self.job.clone();
        used.1.heal_budget = self.heal_budget;
        used.1.edit_budget = self.edit_budget;
        self.revisions.insert(0, used);
        self.revisions.truncate(REVISIONS);
        Ok((Some(commit), &mut self.revisions[0].1))
    }

    /// A session over `files`, kept among the revisions by `rev` and the
    /// files' hash, so asking again with the same files reuses it.
    fn at_files(&mut self, rev: &str, files: Files) -> Result<(Option<String>, &mut Session)> {
        let key = format!(
            "{rev}\0{}",
            crate::annotation::hash(&canonical_files(&files))
        );
        let i = match self.revisions.iter().position(|(t, _)| *t == key) {
            Some(i) => i,
            None => {
                let s = self.over(files)?;
                self.revisions.push((key, s));
                self.revisions.len() - 1
            }
        };
        let mut used = self.revisions.remove(i);
        used.1.job = self.job.clone();
        used.1.heal_budget = self.heal_budget;
        used.1.edit_budget = self.edit_budget;
        self.revisions.insert(0, used);
        self.revisions.truncate(REVISIONS);
        Ok((None, &mut self.revisions[0].1))
    }

    /// The files a `draft:<name>` revision names and how answers name it
    /// (`{rev, draft, annotations}`, the IDs laid); `None` for any other
    /// revision.
    pub fn draft_files(&mut self, rev: &str) -> Result<Option<(Value, Files)>> {
        let Some(name) = rev.strip_prefix(DRAFT) else {
            return Ok(None);
        };
        if name.is_empty() {
            return Err(Error::new(
                crate::error::Code::InvalidParam,
                "a draft is named by its participant: draft:<name>",
            )
            .with("rev", rev));
        }
        let by = crate::annotation::By {
            participant: name.to_owned(),
            kind: crate::annotation::AuthorKind::Human,
        };
        let (files, laid) = crate::annotation::propose::laid(self, &by);
        let ids: Vec<String> = laid.iter().map(|a| a.id.to_string()).collect();
        let named = json!({"rev": rev, "draft": name, "annotations": ids});
        Ok(Some((named, files)))
    }

    /// The files an `annotation:<id>` revision names, how answers name it
    /// (`{rev, annotation, stale}`), and the files its change saw that
    /// have moved since (`annotation_stale`'s, empty while it applies);
    /// `None` for any other revision.
    pub fn annotation_files(&mut self, rev: &str) -> Result<Option<(Value, Files, Vec<Value>)>> {
        let Some(id) = rev.strip_prefix(ANNOTATION) else {
            return Ok(None);
        };
        let working = self.snapshot();
        let all = crate::annotation::read_all(&working);
        let a = crate::doc::annotation::check_id(id)
            .ok()
            .and_then(|i| all.get(&i).cloned())
            .ok_or_else(|| {
                Error::new(
                    crate::error::Code::AnnotationNotFound,
                    format!("no annotation {id}"),
                )
                .with("annotation", id)
            })??;
        let Some(change) = &a.change else {
            return Err(Error::new(
                crate::error::Code::InvalidParam,
                format!("annotation {id} proposes no change: it is no revision"),
            )
            .with("annotation", id));
        };
        let readable = crate::annotation::readable(&all);
        let mut files = working.clone();
        for before in crate::annotation::chain(&readable, &a, &working) {
            crate::annotation::lay(&mut files, before.change.as_ref().expect("in a chain"));
        }
        crate::annotation::lay(&mut files, change);
        let stale = crate::annotation::derive(self, &all, &a).stale;
        let named = json!({"rev": rev, "annotation": id, "stale": !stale.is_empty()});
        Ok(Some((named, files, stale)))
    }

    /// The worktree a `worktree:<path>` revision names, and its project
    /// files now: checked as this session checks its own (a file read
    /// again only when its size or time moved), never through that
    /// worktree's daemon. `None` for any other revision; `worktree_not_found`
    /// for a path that isn't a worktree holding the project.
    pub fn worktree_files(
        &mut self,
        rev: &str,
    ) -> Result<Option<(crate::git::Worktree, Files, String)>> {
        let Some(path) = worktree_path(rev) else {
            return Ok(None);
        };
        if !path.is_absolute() {
            return Err(Error::new(
                crate::error::Code::InvalidParam,
                format!(
                    "a worktree is named by an absolute path, not {}",
                    path.display()
                ),
            )
            .with("rev", rev));
        }
        let repo = crate::git::repo(self.root())?;
        let w = repo.worktree(path)?;
        if w.current && !self.frozen {
            return Ok(Some((w, self.snapshot(), self.digest())));
        }
        let stamps = self.worktrees.entry(w.root.clone()).or_default();
        stamps.scan(&w.root, listed(&w.root)?)?;
        let files = Files::clone(&stamps.snapshot());
        let digest = stamps.digest();
        Ok(Some((w, files, digest)))
    }

    /// The session over another worktree's working files: kept with the
    /// revisions while its files stay as they are, and made again (from
    /// this session's results) when they change.
    fn at_worktree(&mut self, rev: &str) -> Result<&mut Session> {
        let (w, files, digest) = self.worktree_files(rev)?.expect("a worktree");
        if w.current {
            return Ok(self);
        }
        let mine = format!("{WORKTREE}{}\0", w.root.display());
        let key = format!("{mine}{digest}");
        self.revisions
            .retain(|(t, _)| !t.starts_with(&mine) || *t == key);
        let i = match self.revisions.iter().position(|(t, _)| *t == key) {
            Some(i) => i,
            None => {
                let s = Session::frozen(self, files)?;
                self.revisions.push((key, s));
                self.revisions.len() - 1
            }
        };
        let mut used = self.revisions.remove(i);
        used.1.job = self.job.clone();
        used.1.heal_budget = self.heal_budget;
        used.1.edit_budget = self.edit_budget;
        self.revisions.insert(0, used);
        self.revisions.truncate(REVISIONS);
        Ok(&mut self.revisions[0].1)
    }

    pub fn root(&self) -> &Path {
        &self.project.root
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// `path` relative to the project, with `/`.
    fn rel(&self, path: &Path) -> String {
        crate::doc::source::relative(self.root(), path)
    }

    /// Writes a JSON document in canonical form: the folder's file, or a
    /// capture session's record of it. Every handler writes project files
    /// through the session (`annotation::tests` checks the sources), so a
    /// request run in a capture session writes nothing.
    pub fn write_json(&mut self, path: &Path, v: &Value) -> Result<()> {
        self.write_bytes(path, crate::doc::canonical::to_string(v).as_bytes())
    }

    /// [`Session::write_json`] of bytes.
    pub fn write_bytes(&mut self, path: &Path, bytes: &[u8]) -> Result<()> {
        let rel = self.rel(path);
        match &mut self.sink {
            Sink::Disk => {
                self.job.writing();
                // A capture's goes to the arm below.
                // no session: the session's own write to the folder
                crate::doc::source::write_atomic(path, bytes)
            }
            Sink::Capture {
                writes, pending, ..
            } => {
                writes.insert(rel.clone(), Some(Bytes::from(bytes)));
                pending.push(rel);
                Ok(())
            }
        }
    }

    /// Deletes a project file (and, on disk, the folders under `parts/`
    /// it leaves empty); one already gone is no error.
    pub fn remove_file(&mut self, path: &Path) -> Result<()> {
        let rel = self.rel(path);
        let root = self.root().to_path_buf();
        match &mut self.sink {
            Sink::Disk => match fs::metadata(path) {
                Ok(_) => {
                    self.job.writing();
                    // no session: the session's own removal from the folder
                    crate::doc::project::remove_file(&root, path)
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(Error::io(path, &e)),
            },
            Sink::Capture {
                writes, pending, ..
            } => {
                writes.insert(rel.clone(), None);
                pending.push(rel);
                Ok(())
            }
        }
    }

    /// A project file's bytes as this session has them: a capture's write
    /// first, else as last read. `None` for a file there isn't.
    pub fn read_file(&self, path: &Path) -> Option<Bytes> {
        if let Sink::Capture { writes, .. } = &self.sink
            && let Some(w) = writes.get(&self.rel(path))
        {
            return w.clone();
        }
        self.fresh.stamps().shared(path)
    }

    /// [`Session::read_file`] as text; `io` naming the path when there is
    /// no such file or it isn't UTF-8.
    pub fn read_text(&self, path: &Path) -> Result<String> {
        let bytes = self.read_file(path).ok_or_else(|| {
            Error::new(
                crate::error::Code::Io,
                format!("{} doesn't exist", path.display()),
            )
            .with("path", path)
        })?;
        String::from_utf8(bytes.to_vec()).map_err(|_| {
            Error::new(
                crate::error::Code::Io,
                format!("{} isn't UTF-8", path.display()),
            )
            .with("path", path)
        })
    }

    pub fn has_file(&self, path: &Path) -> bool {
        self.read_file(path).is_some()
    }

    /// The project's revision as this session's files give it.
    pub fn project_revision(&self) -> Result<String> {
        crate::config::project_revision_from(&|name: &str| {
            Ok(self.read_file(&self.root().join(name)).map(|b| b.to_vec()))
        })
    }

    /// `conflict` unless the project is at `expected`.
    pub fn check_project_revision(&self, expected: Option<&str>) -> Result<String> {
        crate::config::check_revision_is(self.project_revision()?, expected)
    }

    /// A capture session over `files`: requests run in it check and build
    /// as over those files, and what they write is kept
    /// ([`Session::captured`]) and read back, never put on disk.
    pub(crate) fn capturing(&self, files: Files) -> Result<Session> {
        let mut s = self.over(files)?;
        s.sink = Sink::Capture {
            writes: BTreeMap::new(),
            pending: Vec::new(),
            deferred: None,
        };
        Ok(s)
    }

    /// What a capture session's requests wrote: each file's bytes, or
    /// `None` for a deletion.
    pub(crate) fn captured(&self) -> BTreeMap<String, Option<Bytes>> {
        match &self.sink {
            Sink::Capture { writes, .. } => writes.clone(),
            Sink::Disk => BTreeMap::new(),
        }
    }

    /// Whether this is a capture session ([`Session::capturing`]): what it
    /// writes is kept, never put on disk.
    pub(crate) fn captures(&self) -> bool {
        matches!(self.sink, Sink::Capture { .. })
    }

    /// Defers this capture session's mate solves until
    /// [`Session::take_deferred`] (plan 31.C). A disk session solves as it
    /// goes.
    pub(crate) fn defer_solves(&mut self) {
        if let Sink::Capture { deferred, .. } = &mut self.sink {
            *deferred = Some(crate::mate::Deferred::default());
        }
    }

    /// Whether this session defers its solves.
    pub(crate) fn defers_solves(&self) -> bool {
        matches!(
            self.sink,
            Sink::Capture {
                deferred: Some(_),
                ..
            }
        )
    }

    /// Notes `part` (with `assembled`, as an assembly whose instances or
    /// mates were written) if this session defers its solves: whether it
    /// does.
    pub(crate) fn note_deferred(&mut self, part: &Id, assembled: bool) -> bool {
        let Sink::Capture {
            deferred: Some(d), ..
        } = &mut self.sink
        else {
            return false;
        };
        if assembled {
            d.assembled.insert(part.clone());
        } else {
            d.parts.insert(part.clone());
        }
        true
    }

    /// Notes feature `feature` of `part` to be judged for having no
    /// effect at the batch's end (#1944), if this session defers its
    /// solves: whether it does.
    pub(crate) fn note_no_effect(&mut self, part: &Id, feature: &Id) -> bool {
        let Sink::Capture {
            deferred: Some(d), ..
        } = &mut self.sink
        else {
            return false;
        };
        d.judge.push(crate::mate::Judge {
            part: part.clone(),
            feature: feature.clone(),
            op: usize::MAX,
        });
        true
    }

    /// Gives op `op` the features noted since the last op
    /// ([`Session::note_no_effect`]).
    pub(crate) fn stamp_no_effect(&mut self, op: usize) {
        if let Sink::Capture {
            deferred: Some(d), ..
        } = &mut self.sink
        {
            for j in d.judge.iter_mut().filter(|j| j.op == usize::MAX) {
                j.op = op;
            }
        }
    }

    /// What it keeps of assembly `part` while a batch adds to it and
    /// nothing else (#1931): `None` once anything else was written.
    pub(crate) fn growing(&mut self, part: &Id) -> Option<&mut crate::growing::Growing> {
        let epoch = self.epoch;
        self.growing
            .as_mut()
            .filter(|g| g.epoch == epoch && g.part == *part)
    }

    /// Notes that the last write added a feature to assembly `part`, if
    /// this session defers its solves: the next add may be cheaper.
    pub(crate) fn grew(&mut self, part: &Id) {
        #[cfg(test)]
        if crate::growing::testing::OFF.get() {
            return;
        }
        if self.defers_solves() {
            self.growing = Some(crate::growing::Growing::new(part.clone(), self.epoch));
        }
    }

    /// Writes instance or mate `f` as feature `id`, listed last, of the
    /// assembly this session is growing, and takes both files in without
    /// reading the assembly again (#1931): just what `save::save` leaves.
    /// `false`, with nothing written, when it isn't growing `part` or `f`
    /// changes more of it than its own entry (`Project::grow`).
    pub(crate) fn grow(&mut self, part: &Id, id: &Id, f: &Feature) -> Result<bool> {
        if self.growing(part).is_none() || !self.defers_solves() {
            return Ok(false);
        }
        let Some(mut g) = self.growing.take() else {
            return Ok(false);
        };
        let mut pieces = match g.pieces.take() {
            Some(p) => p,
            None => match self.project.pieces(&self.files(), part) {
                Some(p) => p,
                None => return Ok(false),
            },
        };
        let p = self.project.part(part)?;
        let Ok(file) = &p.file else {
            return Ok(false);
        };
        // The item numbers `save::save` would leave: the same, but for a
        // part the assembly places for the first time.
        let mut items = file.items.clone();
        let mut same = true;
        if let Feature::Instance(i) = f {
            let key = crate::doc::files::item_key(&i.part, &i.rev);
            if !items.contains_key(&key) {
                let before = ryupdm::items::placed(p);
                let mut after = before.clone();
                if !after.contains(&key) {
                    after.push(key);
                }
                items = ryupdm::items::assigned(&items, &before, &after, true);
                same = false;
            }
        }
        let kept = g.list.take().filter(|_| same);
        let list = match kept.and_then(|l| crate::growing::listed_after(&l, id)) {
            Some(l) => l,
            None => {
                let mut list = PartFile {
                    kind: file.kind,
                    features: file.features.clone(),
                    items: items.clone(),
                };
                list.features.push(id.clone());
                crate::doc::canonical::to_string(&list.to_json())
            }
        };
        let list_bytes = list.clone().into_bytes();
        let bytes = crate::doc::canonical::to_string(&f.to_json()).into_bytes();
        let one = (id, &bytes[..]);
        if !(self.project).grow(part, &mut pieces, one, &list_bytes, items) {
            return Ok(false);
        }
        let root = self.root().to_path_buf();
        for (path, bytes) in [
            (crate::doc::project::feature_path(&root, part, id), bytes),
            (crate::doc::project::part_path(&root, part), list_bytes),
        ] {
            let rel = self.rel(&path);
            let bytes = Bytes::from(bytes);
            self.fresh.lay(&rel, Arc::clone(&bytes));
            if let Sink::Capture { writes, .. } = &mut self.sink {
                writes.insert(rel, Some(bytes));
            }
        }
        self.after_change();
        // The files read whole again say the same.
        debug_assert!(
            (self.project.pieces(&self.files(), part)).is_some_and(|p| p == pieces)
                && self.project.parts[part]
                    .file
                    .as_ref()
                    .is_ok_and(|f| { crate::doc::canonical::to_string(&f.to_json()) == list }),
            "{part} grown by {id} isn't what its files hold"
        );
        g.epoch = self.epoch;
        g.pieces = Some(pieces);
        g.list = Some(list);
        if let Feature::Instance(i) = f {
            g.placeable.insert((i.part.clone(), i.rev.clone()));
        }
        self.growing = Some(g);
        #[cfg(test)]
        crate::growing::testing::GREW.set(crate::growing::testing::GREW.get() + 1);
        Ok(true)
    }

    /// The features noted to be judged for having no effect, taken.
    pub(crate) fn take_no_effect(&mut self) -> Vec<crate::mate::Judge> {
        match &mut self.sink {
            Sink::Capture {
                deferred: Some(d), ..
            } => std::mem::take(&mut d.judge),
            _ => Vec::new(),
        }
    }

    /// What it noted, and solving as it goes again.
    pub(crate) fn take_deferred(&mut self) -> Option<crate::mate::Deferred> {
        match &mut self.sink {
            Sink::Capture { deferred, .. } => deferred.take(),
            Sink::Disk => None,
        }
    }

    /// Brings the session up to date with the files. Returns whether the
    /// project was reloaded.
    pub fn refresh(&mut self) -> Result<bool> {
        Ok(!self.refresh_changes()?.is_empty())
    }

    /// [`Session::refresh`], returning the files that changed (relative,
    /// with `/`) and how: `created`, `modified` or `deleted`.
    pub fn refresh_changes(&mut self) -> Result<Vec<(String, &'static str)>> {
        if let Sink::Capture {
            writes, pending, ..
        } = &mut self.sink
        {
            let mut paths = std::mem::take(pending);
            if paths.is_empty() {
                return Ok(Vec::new());
            }
            paths.sort();
            paths.dedup();
            let mut files = self.fresh.stamps().snapshot().as_ref().clone();
            let mut changes = Vec::new();
            for p in &paths {
                match &writes[p] {
                    Some(b) => {
                        let how = if files.contains_key(p) {
                            "modified"
                        } else {
                            "created"
                        };
                        files.insert(p.clone(), Arc::clone(b));
                        changes.push((p.clone(), how));
                    }
                    None => {
                        if files.remove(p).is_some() {
                            changes.push((p.clone(), "deleted"));
                        }
                    }
                }
            }
            self.fresh.freeze(files.clone());
            self.project.reload_from(&files, &paths)?;
            self.after_change();
            return Ok(changes);
        }
        if self.frozen {
            return Ok(Vec::new());
        }
        let changes = self.fresh.check::<crate::Cad>(false)?;
        if !changes.is_empty() {
            let paths: Vec<String> = changes.iter().map(|(p, _)| p.clone()).collect();
            let held = Held {
                root: &self.project.root.clone(),
                stamps: self.fresh.stamps(),
            };
            let loaded = self.project.reload_from(&held, &paths);
            self.loaded(loaded, &changes)?;
        }
        Ok(changes)
    }

    /// [`Session::refresh_changes`] over every file the project depends
    /// on, not only those file events named: after ryucad itself had Git
    /// write the working tree (`branch.switch`), before any event came.
    /// A capture or frozen session is refreshed as usual.
    pub fn rescan(&mut self) -> Result<Vec<(String, &'static str)>> {
        if self.frozen || !matches!(self.sink, Sink::Disk) {
            return self.refresh_changes();
        }
        let root = self.project.root.clone();
        let changes = self.fresh.check_all::<crate::Cad>()?;
        if !changes.is_empty() {
            let paths: Vec<String> = changes.iter().map(|(p, _)| p.clone()).collect();
            let held = Held {
                root: &root,
                stamps: self.fresh.stamps(),
            };
            let loaded = self.project.reload_from(&held, &paths);
            self.loaded(loaded, &changes)?;
        }
        Ok(changes)
    }

    /// After `changes` were `loaded`; ones that couldn't be are the next
    /// check's again, or the project would stay as it was before them.
    fn loaded(&mut self, loaded: Result<()>, changes: &[(String, &'static str)]) -> Result<()> {
        if loaded.is_err() {
            self.fresh.owe(changes.to_vec());
        }
        self.after_change();
        loaded
    }

    /// What a change to the files lets go: the results their writes made
    /// stale, from the folder or a capture alike.
    fn after_change(&mut self) {
        self.epoch += 1;
        let live = &self.project.parts;
        // An assembly's key is its revision, then its children's.
        self.store.results.retain(|id, (key, _)| {
            live.get(id)
                .is_some_and(|p| key.split('+').next() == Some(p.revision.as_str()))
        });
        self.store.caches.retain(|id, _| live.contains_key(id));
        self.store.budget.changed();
        let current = |id: &Id, key: &str| {
            live.get(id)
                .is_some_and(|p| key.split('+').next() == Some(p.revision.as_str()))
        };
        self.store.models.retain(current);
        self.store
            .summaries
            .retain(|id, (key, ..)| current(id, key));
        self.store.budget.retain(|id| live.contains_key(id));
        let styles = self.caches.file_styles_mut();
        styles.retain(|id| live.contains_key(id));
        self.caches.changed(Moved::Files);
    }

    /// How many times the files have changed under this session.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// What the session keeps only to answer faster (see [`Caches`]).
    pub fn caches(&self) -> &Caches {
        &self.caches
    }

    /// [`Session::caches`], to fill or let go of.
    pub fn caches_mut(&mut self) -> &mut Caches {
        &mut self.caches
    }

    /// The request being answered's progress and cancel (no job between
    /// requests).
    pub fn job(&self) -> &Job {
        &self.job
    }

    /// Takes `job` for the request about to be answered, and
    /// `Job::default()` after it.
    pub fn set_job(&mut self, job: Job) {
        self.job = job;
    }

    /// The work units each imported body may heal in.
    pub fn heal_budget(&self) -> u64 {
        self.heal_budget
    }

    /// The work units each direct edit may spend.
    pub fn edit_budget(&self) -> u64 {
        self.edit_budget
    }

    /// Each part's rebuild and its results, as the session holds them.
    pub(crate) fn store(&self) -> &Store {
        &self.store
    }

    /// Keeps `part`'s holes beside the rebuild of `hash` they were found
    /// in (see [`crate::holes::list`]).
    pub(crate) fn put_holes(&mut self, part: Id, hash: String, holes: Arc<crate::holes::Holes>) {
        self.store.holes.insert(part, (hash, holes));
    }

    /// Keeps `asm`'s joints beside the key they were found under (see
    /// [`crate::fasteners::joints`]).
    pub(crate) fn put_joints(
        &mut self,
        asm: Id,
        key: String,
        joints: Arc<crate::fasteners::Joints>,
    ) {
        self.store.joints.insert(asm, (key, joints));
    }

    /// Fetches made for the request being answered, to take.
    pub(crate) fn prefetched_mut(&mut self) -> &mut crate::deps::Prefetched {
        &mut self.prefetched
    }

    /// The catalogue cache's folder.
    pub fn components_root(&self) -> Result<PathBuf> {
        match &self.components_root {
            Some(p) => Ok(p.clone()),
            None => crate::components::cache::root(),
        }
    }

    /// Points the catalogue cache somewhere else (tests).
    pub fn set_components_root(&mut self, root: PathBuf) {
        self.components_root = Some(root);
    }

    pub(crate) fn diagnosed_mut(&mut self) -> &mut Option<Result<Value>> {
        &mut self.diagnosed
    }

    /// Takes note that a request that writes is about to be answered.
    pub(crate) fn note_write(&mut self) {
        self.wrote += 1;
    }

    /// Which state of the project this is: two looks that give the same
    /// mark had no change between them that the session knows of, in its
    /// files or by a request that writes anything else (Git's, say).
    pub(crate) fn mark(&self) -> (u64, u64, u64) {
        (self.number, self.epoch, self.wrote)
    }

    pub(crate) fn synced_mut(&mut self) -> &mut Option<Result<Value>> {
        &mut self.synced
    }

    /// Other projects' labels as resolved (see the field).
    #[allow(clippy::type_complexity)]
    pub(crate) fn foreign_pins_mut(
        &mut self,
    ) -> &mut BTreeMap<
        (crate::doc::id::ProjectId, Id, String),
        (String, Result<crate::assembly::Pinned>),
    > {
        &mut self.foreign_pins
    }

    /// The dependency cache this session reads, if it has one yet.
    pub(crate) fn held_deps_cache(&self) -> Option<ryupdm::deps::Cache> {
        self.deps_cache.clone()
    }

    /// The dependency cache's slot, for tests that give one of their own.
    #[cfg(test)]
    pub(crate) fn deps_cache_slot(&mut self) -> &mut Option<ryupdm::deps::Cache> {
        &mut self.deps_cache
    }

    /// Each assembly's (and each part inserting another's) key for
    /// subscribers, for those that build: its
    /// revision, its rebuild's hash and the pins of the labels it places,
    /// all from one rebuild.
    pub(crate) fn assembly_keys(&mut self) -> BTreeMap<Id, String> {
        let assemblies: Vec<Id> = self
            .project
            .parts
            .iter()
            .filter(|(_, p)| crate::assembly::reads_parts(p))
            .map(|(id, _)| id.clone())
            .collect();
        let mut out = BTreeMap::new();
        let _ = self.rebuild(|r| {
            for id in assemblies {
                let rev = r.project().parts[&id].revision.clone();
                let Ok(res) = r.result(&id) else { continue };
                let pins: Vec<String> = res
                    .features
                    .iter()
                    .filter_map(|(_, o)| {
                        let o = o.as_ref().ok()?;
                        match o.instance() {
                            Some(i) => i.model.pin.as_ref(),
                            None => o.inserted()?.pin.as_ref(),
                        }
                    })
                    .map(|p| format!("{p:?}"))
                    .collect();
                out.insert(id.clone(), format!("{rev}+{}+{}", res.hash, pins.join(",")));
            }
            Ok(())
        });
        out
    }

    /// Takes in what this session just wrote. Every write goes through here
    /// before it answers, so the project, the stamps and the snapshot
    /// agree with the files.
    pub fn reload(&mut self) -> Result<()> {
        self.refresh_changes().map(drop)
    }

    /// Every file the project's state depends on, as last read: what the
    /// activity log keeps of a change.
    pub fn snapshot(&self) -> Files {
        Files::clone(&self.fresh.stamps().snapshot())
    }

    /// [`Self::snapshot`], shared: a pointer, where the caller only reads
    /// it (a write's files before and after, for the activity log).
    pub fn files(&self) -> std::sync::Arc<Files> {
        self.fresh.stamps().snapshot()
    }

    /// A hash of every file the project's state depends on, as last read.
    pub fn digest(&self) -> String {
        self.fresh.stamps().digest()
    }

    /// The rebuild of `part`, from the cache when nothing it reads has
    /// changed: its files and, for an assembly, the models of what it
    /// places, rebuilt first.
    pub fn rebuilt(&mut self, part: &Id) -> Result<&PartResult> {
        self.project.part(part)?;
        self.store.budget.pin(part);
        self.rebuild(|r| r.result(part).map(|_| ()))?;
        Ok(&self.store.results[part].1)
    }

    /// The rebuild of `part`, a proposed edit of one of the project's
    /// parts, over this session's results for everything else; kept
    /// nowhere, so the session is as it was.
    pub fn rebuilt_as(&mut self, part: Part) -> Result<PartResult> {
        let id = part.id.clone();
        let mut project = self.project.clone();
        // The labels the part as proposed reads (a new insert's), looked
        // up beside those the files reach.
        let extra: Vec<crate::assembly::Node> = part
            .features
            .values()
            .filter_map(|f| crate::assembly::reads_node(f.as_ref().ok()?))
            .filter(|(_, rev)| *rev != Rev::Working)
            .collect();
        let pins = if extra.is_empty() {
            self.pins()?
        } else {
            let mut with = self.project.clone();
            with.parts.insert(id.clone(), part.clone());
            crate::assembly::pins_from(&with, extra, |part, rev, within| {
                crate::release::pinned_rev_within(self, part, rev, within)
            })
        };
        project.parts.insert(id.clone(), part);
        let mut store = self.store.clone();
        // Its revision is the files', which the edit hasn't changed.
        store.results.remove(&id);
        let mut r = Rebuild::new(&project, &pins, store);
        r.job = self.job.clone();
        r.heal_budget = self.heal_budget;
        r.edit_budget = self.edit_budget;
        Ok(r.result(&id)?.clone())
    }

    /// The model of `part` at `rev`: what an instance of it places. A
    /// label no instance or insert places yet is looked up too.
    pub fn model(&mut self, part: &Id, rev: &Rev) -> Result<Arc<Model>> {
        let extra = match rev {
            Rev::Working => Vec::new(),
            rev => vec![(part.clone(), rev.clone())],
        };
        let mut out = None;
        self.rebuild_with(extra, |r| {
            out = Some(r.model(part, rev));
            Ok(())
        })?;
        out.expect("asked")
    }

    /// A session over the project's files with `writes` laid over them
    /// (bytes, or `None` for a file deleted), starting from what this one
    /// has built and learnt: what a write would leave, rebuilt without
    /// writing anything.
    pub(crate) fn proposed(&self, writes: &BTreeMap<String, Option<Vec<u8>>>) -> Result<Session> {
        let mut files = self.snapshot();
        for (path, bytes) in writes {
            match bytes {
                Some(b) => files.insert(path.clone(), b.as_slice().into()),
                None => files.remove(path),
            };
        }
        self.over(files)
    }

    /// A session over `files` (a merge made in memory, say), starting from
    /// what this one has built and learnt, its parts' results taken where
    /// their revisions agree.
    pub(crate) fn over(&self, files: Files) -> Result<Session> {
        let mut s = Session::frozen(self, files)?;
        // Its parts' results are this session's while their revisions
        // are.
        for (id, (key, r)) in &self.store.results {
            if s.project
                .parts
                .get(id)
                .is_some_and(|p| key.split('+').next() == Some(&p.revision))
            {
                s.store.results.insert(id.clone(), (key.clone(), r.clone()));
            }
        }
        Ok(s)
    }

    /// Rebuilds those of `parts` that aren't assemblies side by side,
    /// keeping each as [`Session::rebuilt`] would: an import of many parts
    /// heals their bodies in parallel.
    pub fn rebuild_parts(&mut self, parts: &[Id]) -> Result<()> {
        self.rebuild(|r| r.build_parts(parts))
    }

    /// Those of `parts` with a field body, in their order, each with the
    /// features that found one: read from the parts' files, no rebuild
    /// fetched. Fetching every part's brought back, and held until the
    /// request answered, all the budget had let go (#2371).
    pub(crate) fn field_founders(
        &mut self,
        parts: &[crate::assembly::Node],
    ) -> Result<Vec<(crate::assembly::Node, BTreeSet<Id>)>> {
        let mut out = Vec::new();
        let labels = parts.iter().filter(|(_, rev)| *rev != Rev::Working);
        self.rebuild_with(labels.cloned().collect(), |r| {
            for at in parts {
                let founders = crate::field::founders(r.files(&at.0, &at.1)?);
                if !founders.is_empty() {
                    out.push((at.clone(), founders));
                }
            }
            Ok(())
        })?;
        Ok(out)
    }

    /// The field bodies of `parts`, in their order: each one's part and the
    /// feature that found it, built or failed. Only the parts with one
    /// ([`Session::field_founders`]) have their rebuilds fetched.
    pub(crate) fn field_bodies(
        &mut self,
        parts: &[crate::assembly::Node],
    ) -> Result<Vec<(Id, Id)>> {
        let mut out = Vec::new();
        for ((part, rev), founders) in self.field_founders(parts)? {
            let (_, result, _) = self.node(&part, &rev)?;
            let bodies = crate::field::bodies(&founders, &result);
            out.extend(bodies.iter().map(|(f, _)| (part.clone(), (*f).clone())));
        }
        Ok(out)
    }

    /// `part` at `rev` as rebuilt, every part it places first: its files,
    /// its rebuild, and for a release label how the label resolved. A
    /// label no instance places is looked up too.
    pub fn node(
        &mut self,
        part: &Id,
        rev: &Rev,
    ) -> Result<(Part, PartResult, Option<crate::assembly::Pin>)> {
        self.store.budget.pin(part);
        let extra = match rev {
            Rev::Working => Vec::new(),
            rev => vec![(part.clone(), rev.clone())],
        };
        let mut out = None;
        self.rebuild_with(extra, |r| {
            out = Some(r.node(part, rev));
            Ok(())
        })?;
        out.expect("asked")
    }

    /// [`Session::node`] for `part` at `rev` and for every part and
    /// revision it places, at any depth, all in one rebuild: what an
    /// export of an assembly of thousands of parts walks.
    #[allow(clippy::type_complexity)]
    pub fn nodes(
        &mut self,
        part: &Id,
        rev: &Rev,
    ) -> Result<BTreeMap<(Id, Rev), (Part, PartResult, Option<crate::assembly::Pin>)>> {
        let mut out = BTreeMap::new();
        self.each_node(part, rev, |r, at| {
            out.insert(at.clone(), r.node(&at.0, &at.1)?);
            Ok(())
        })?;
        Ok(out)
    }

    /// Runs `f` for `part` at `rev` and for every part and revision it
    /// places, at any depth, each once, all in one rebuild. `f` reads it
    /// with [`Rebuild::seen`], which copies nothing, or a leaf with
    /// [`Rebuild::model`], which fetches no rebuild the budget let go
    /// (#2422): a view of thousands of parts looks at each this way.
    pub(crate) fn each_node(
        &mut self,
        part: &Id,
        rev: &Rev,
        mut f: impl FnMut(&mut Rebuild, &crate::assembly::Node) -> Result<()>,
    ) -> Result<()> {
        let extra = match rev {
            Rev::Working => Vec::new(),
            rev => vec![(part.clone(), rev.clone())],
        };
        self.rebuild_with(extra, |r| {
            let mut found = BTreeSet::from([(part.clone(), rev.clone())]);
            let mut todo = vec![(part.clone(), rev.clone())];
            while let Some(at) = todo.pop() {
                if r.leaf(&at.0, &at.1) {
                    f(r, &at)?;
                    continue;
                }
                let (_, result) = r.seen(&at.0, &at.1)?;
                // Each part once, however many times it is placed here.
                let mut placed = BTreeSet::new();
                for (_, o) in &result.features {
                    match o {
                        Ok(crate::rebuild::Output::Instance(p)) => {
                            placed.insert((&p.part, &p.rev));
                        }
                        Ok(crate::rebuild::Output::Copies(c)) => {
                            placed.extend(c.copies.iter().map(|c| (&c.placed.part, &c.placed.rev)));
                        }
                        _ => {}
                    }
                }
                for (p, rev) in placed {
                    let to = (p.clone(), rev.clone());
                    if found.insert(to.clone()) {
                        todo.push(to);
                    }
                }
                f(r, &at)?;
            }
            Ok(())
        })
    }

    /// The failing features of each of `parts` that has any, each part's in
    /// its list order, all in one rebuild. They are read from the parts'
    /// models, which are kept where the budget lets a part's rebuild go, so
    /// none is built again for them (#2294). A part no model is made of is
    /// passed over.
    pub(crate) fn failing_of(
        &mut self,
        parts: &[Id],
    ) -> Result<Vec<(Id, crate::assembly::Failing)>> {
        let mut out = Vec::new();
        self.rebuild(|r| {
            for id in parts {
                match r.model(id, &Rev::Working) {
                    Ok(m) => out.extend(m.failing.clone().map(|f| (id.clone(), f))),
                    Err(e) if e.code == crate::error::Code::Cancelled => return Err(e),
                    Err(_) => {}
                }
            }
            Ok(())
        })?;
        for (id, failing) in &mut out {
            for (_, e) in failing {
                *e = self.explain(id, e.clone());
            }
        }
        Ok(out)
    }

    /// Runs `f` over an [`assembly::Rebuild`](crate::assembly::Rebuild)
    /// holding this session's results and caches, and keeps what it
    /// built: each part it rebuilt with its errors explained and its names
    /// learnt.
    fn rebuild(&mut self, f: impl FnOnce(&mut Rebuild) -> Result<()>) -> Result<()> {
        self.rebuild_with(Vec::new(), f)
    }

    /// [`Session::rebuild`], with the release labels `extra` looked up
    /// beside those the project's instances reach.
    fn rebuild_with(
        &mut self,
        extra: Vec<crate::assembly::Node>,
        f: impl FnOnce(&mut Rebuild) -> Result<()>,
    ) -> Result<()> {
        let pins = if extra.is_empty() {
            self.pins()?
        } else {
            let project = self.project.clone();
            crate::assembly::pins_from(&project, extra, |part, rev, within| {
                crate::release::pinned_rev_within(self, part, rev, within)
            })
        };
        // Found again only when the files or the labels' pins move.
        let key: String = pins
            .iter()
            .map(|((part, rev), p)| match p {
                Ok(p) => format!("{part}@{}:{:?};", rev.text(), p.pin.commit),
                Err(e) => format!("{part}@{}:{:?};", rev.text(), e.code),
            })
            .collect();
        let stamp = (self.epoch, key.clone());
        let cycles = match &self.cycles {
            Some((epoch, k, c)) if *epoch == self.epoch && *k == key => Arc::clone(c),
            _ => {
                // The instances alone decide the cycles: a change that
                // leaves them leaves the cycles, and Tarjan's walk over
                // every part (about 20 ms at 10,000 parts) isn't run
                // again (issue #235).
                let edges = crate::assembly::edges(&self.project, &pins);
                let c = match &self.cycles {
                    Some((_, _, c)) if c.found_over(&edges) => Arc::clone(c),
                    _ => Arc::new(crate::assembly::Cycles::from_edges(edges)),
                };
                self.cycles = Some((self.epoch, key, Arc::clone(&c)));
                c
            }
        };
        self.note_fixed();
        let store = std::mem::take(&mut self.store);
        let mut r = Rebuild::with_cycles(&self.project, &pins, store, cycles);
        r.job = self.job.clone();
        r.stamp = Some(stamp);
        r.heal_budget = self.heal_budget;
        r.edit_budget = self.edit_budget;
        let out = f(&mut r);
        let fresh = std::mem::take(&mut r.fresh);
        let learned = std::mem::take(&mut r.learned);
        self.store = r.store;
        self.keep_fresh(fresh, learned);
        out
    }

    /// Learns the names of the parts just rebuilt, and explains their
    /// failures against these results.
    fn keep_fresh(&mut self, fresh: Vec<Id>, learned: Vec<Name>) {
        // Parts whose rebuilds the budget let go learnt their names first.
        self.learn_names(learned);
        // Worked out side by side, learnt in order.
        let names = {
            let parts: Vec<(&Id, &PartResult)> = fresh
                .iter()
                .map(|id| (id, &self.store.results[id].1))
                .collect();
            names_of_all(&parts)
        };
        for (id, names) in fresh.into_iter().zip(names) {
            self.learn_names(names);
            // Explained against this rebuild, not the one before: which
            // feature took a name away is read from these results.
            let explained: Vec<(usize, Error)> = self.store.results[&id]
                .1
                .features
                .iter()
                .enumerate()
                .filter_map(|(i, (_, r))| Some((i, self.explain(&id, r.as_ref().err()?.clone()))))
                .collect();
            let result = &mut self.store.results.get_mut(&id).expect("just put").1;
            for (i, e) in explained {
                result.features[i].1 = Err(e);
            }
        }
    }

    /// Every release label the project's instances reach, looked up.
    pub(crate) fn pins(&mut self) -> Result<Pins> {
        // Whether any instance names a label, read once per change of the
        // files: a walk of every feature, about 1.5 ms at 10,000 parts,
        // and an edit asks a dozen times (issue #235).
        let labels = match self.labels {
            Some((epoch, any)) if epoch == self.epoch => any,
            _ => {
                let any = self.project.parts.values().any(|p| {
                    p.features.values().any(|f| {
                        matches!(f, Ok(crate::doc::files::Feature::Instance(i))
                            if i.rev != Rev::Working)
                            || matches!(f, Ok(crate::doc::files::Feature::Insert(i))
                                if i.rev != Rev::Working)
                    })
                });
                self.labels = Some((self.epoch, any));
                any
            }
        };
        if !labels {
            return Ok(Pins::new());
        }
        let project = self.project.clone();
        Ok(crate::assembly::pins(&project, |part, rev, within| {
            crate::release::pinned_rev_within(self, part, rev, within)
        }))
    }

    /// `part` as the project's files at `commit` have it, loaded once.
    pub(crate) fn pinned_part(
        &mut self,
        repo: &crate::git::Repo,
        part: &Id,
        commit: &str,
    ) -> Result<Part> {
        let at = (part.clone(), commit.to_owned());
        if let Some(p) = self.pinned_parts.get(&at) {
            return Ok(p.clone());
        }
        let mine = format!("parts/{part}/");
        let all = repo.files(commit)?;
        // The imported files its import features name, with its own and
        // the project's parameters.
        let named: std::collections::BTreeSet<String> = all
            .iter()
            .filter(|(path, _)| path.starts_with(&mine))
            .filter_map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).ok())
            .filter(|v| v["type"] == "import")
            .filter_map(|v| v["file"]["path"].as_str().map(str::to_owned))
            .collect();
        let files: Files = all
            .into_iter()
            .filter(|(path, _)| {
                path == crate::doc::project::MANIFEST
                    || path == crate::doc::project::PARAMETERS
                    || path.starts_with(&mine)
                    || named.contains(path)
            })
            .collect();
        let mut project = Project::load_from(self.root(), &files)?;
        let p = project.parts.remove(part).ok_or_else(|| {
            Error::new(
                crate::error::Code::NotFound,
                format!("{part} isn't in the project at {commit}"),
            )
            .with("part", part)
            .with("commit", commit)
        })?;
        self.pinned_parts.insert(at, p.clone());
        Ok(p)
    }

    /// Reads other projects' releases from `cache` rather than the
    /// machine's: tests and tools with a cache of their own.
    pub fn set_deps_cache(&mut self, cache: ryupdm::deps::Cache) {
        self.deps_cache = Some(cache);
        self.deps_fetched();
    }

    /// The dependency cache this session reads.
    pub(crate) fn deps_cache(&mut self) -> Result<ryupdm::deps::Cache> {
        if self.deps_cache.is_none() {
            self.deps_cache = Some(crate::deps::cache()?);
        }
        Ok(self.deps_cache.clone().expect("just set"))
    }

    /// The reader of the dependency cache, made on first use.
    pub(crate) fn deps_reader(&mut self) -> Result<&mut ryupdm::deps::read::Reader> {
        if self.deps_reader.is_none() {
            self.deps_reader = Some(self.deps_cache()?.reader());
        }
        Ok(self.deps_reader.as_mut().expect("just made"))
    }

    /// Takes the reader of the dependency cache out of the session, for a
    /// borrow of the session's files beside it; [`Session::put_deps_reader`]
    /// gives it back.
    pub(crate) fn take_deps_reader(&mut self) -> Result<ryupdm::deps::read::Reader> {
        self.deps_reader()?;
        Ok(self.deps_reader.take().expect("just made"))
    }

    pub(crate) fn put_deps_reader(&mut self, reader: ryupdm::deps::read::Reader) {
        self.deps_reader = Some(reader);
    }

    /// Forgets the dependency cache's open repositories, after a fetch
    /// changed them, and what was read of other projects through them.
    pub(crate) fn deps_fetched(&mut self) {
        self.deps_reader = None;
        self.foreign_pins.clear();
        self.caches.changed(Moved::Fetched);
    }

    /// The rebuild of `part` this session holds, if it holds one: what
    /// [`Session::rebuilt`] left, read beside the project's files.
    pub(crate) fn cached(&self, part: &Id) -> Option<&PartResult> {
        self.store.results.get(part).map(|(_, r)| r)
    }

    /// The cached rebuild of `part`, to make it wrong in tests.
    #[cfg(test)]
    pub(crate) fn cached_mut(&mut self, part: &Id) -> Option<&mut PartResult> {
        self.store.results.get_mut(part).map(|(_, r)| r)
    }

    /// Adds to `reference_unresolved` what its name was when it last
    /// resolved (`was`: `{kind, from}`), if this session saw it, and
    /// which feature of its solid's chain took it away (`removed_by`):
    /// one that dropped it after the feature before it had it, or the
    /// feature that made it (`was.from.feature`) when that one no longer
    /// does (its sketch drawn again with new IDs).
    pub fn explain(&self, part: &Id, e: Error) -> Error {
        let order = self
            .project
            .parts
            .get(part)
            .map(|p| p.order().to_vec())
            .unwrap_or_default();
        self.explain_in(part, &order, e)
    }

    /// [`Session::explain`] for the part's list as `order` has it: as a
    /// write would leave it.
    pub fn explain_in(&self, part: &Id, order: &[Id], mut e: Error) -> Error {
        use crate::error::Code;
        if !matches!(e.code, Code::ReferenceUnresolved | Code::ReferenceSplit) {
            return e;
        }
        if e.details["connector"].is_string() {
            self.connector_candidates(part, &mut e);
            return e;
        }
        let dependency = e.details["dependency"]
            .as_str()
            .and_then(|d| Id::parse(d, "feature").ok());
        let name = e.details["reference"]
            .as_str()
            .and_then(|r| r.rsplit('/').next())
            .map(str::to_owned);
        let name = name.as_deref();
        let was = dependency
            .as_ref()
            .zip(name.and_then(crate::doc::reference::parse_name))
            .and_then(|(d, n)| self.known.get(&(part.clone(), d.clone()))?.get(&n))
            .map(Known::to_json);
        if let Some(w) = &was {
            e.details["was"] = w.clone();
        }
        // A split's pieces and the feature that split it came from the
        // rebuild's journals already (design 447).
        if e.code == Code::ReferenceSplit {
            return e;
        }
        let reader = e.details["feature"]
            .as_str()
            .and_then(|f| Id::parse(f, "feature").ok());
        let maker = was
            .as_ref()
            .and_then(|w| w["from"]["feature"].as_str())
            .and_then(|f| Id::parse(f, "feature").ok());
        let lost = dependency
            .zip(name.and_then(crate::doc::reference::parse_name))
            .zip(reader);
        let removed = lost.as_ref().and_then(|((solid, name), reader)| {
            self.removed_by(part, order, solid, *name, reader, maker.as_ref())
        });
        if let Some(by) = removed {
            e.details["removed_by"] = serde_json::json!(by);
        }
        // What the name became, written as the reference was (issue #271).
        let candidates = lost
            .and_then(|((solid, name), reader)| {
                let p = self.project.parts.get(part)?;
                let last = crate::solid::Solids::of_order(p, order)
                    .view(&solid, &reader)?
                    .clone();
                Some(self.candidates(part, order, &solid, name, &last))
            })
            .unwrap_or_default();
        let prefix = e.details["reference"]
            .as_str()
            .and_then(|r| r.rsplit_once('/'))
            .map(|(p, _)| p.to_owned());
        if let (Some(prefix), false) = (prefix, candidates.is_empty()) {
            e.details["candidates"] = serde_json::json!(
                candidates
                    .iter()
                    .map(|n| format!("{prefix}/{n}"))
                    .collect::<Vec<_>>()
            );
        }
        e
    }

    /// A mate's connector whose entity is gone from the part an occurrence
    /// places at `working`: what it became in that solid as the part shows
    /// it, written as `<asm>/<path>/<solid>/<name>` (issue #271), and, as
    /// for a part's own references, what the name was when this session
    /// last saw it (`was`, #156).
    fn connector_candidates(&self, asm: &Id, e: &mut Error) {
        if e.details["rev"] != "working" {
            return;
        }
        let (Some(text), Some(placed), Some(solid)) = (
            e.details["connector"].as_str(),
            e.details["part"]
                .as_str()
                .and_then(|p| Id::parse(p, "part").ok()),
            e.details["solid"]
                .as_str()
                .and_then(|s| Id::parse(s, "feature").ok()),
        ) else {
            return;
        };
        let text = text.to_owned();
        let Some((prefix, name)) = text.rsplit_once('/') else {
            return;
        };
        let (Some(name), Some(p)) = (
            crate::doc::reference::parse_name(name),
            self.project.parts.get(&placed),
        ) else {
            return;
        };
        let order = p.order().to_vec();
        let Some(tip) = crate::solid::Solids::of_order(p, &order)
            .chain(&solid)
            .and_then(|c| c.last().cloned())
        else {
            return;
        };
        let was = self
            .known
            .get(&(placed.clone(), solid.clone()))
            .and_then(|k| k.get(&name));
        if let Some(w) = was {
            e.details["was"] = w.to_json();
        }
        let candidates = self.candidates(&placed, &order, &solid, name, &tip);
        if !candidates.is_empty() {
            e.details["candidates"] = serde_json::json!(
                candidates
                    .iter()
                    .map(|n| format!("{asm}/{prefix}/{n}"))
                    .collect::<Vec<_>>()
            );
        }
    }

    /// What `name` of `solid` became through the journals of its chain up
    /// to and including `last`, in the cached rebuild.
    fn candidates(
        &self,
        part: &Id,
        order: &[Id],
        solid: &Id,
        name: ryukei::name::Name,
        last: &Id,
    ) -> Vec<ryukei::name::Name> {
        let (Some(p), Some((_, result))) =
            (self.project.parts.get(part), self.store.results.get(part))
        else {
            return Vec::new();
        };
        crate::rebuild::successors(p, order, result, solid, last, name)
    }

    /// The feature of `solid`'s chain, before `reader`, that left the
    /// solid without `name` after the one before it had it, or `maker`
    /// itself when its own result lacks it, in the cached rebuild.
    fn removed_by(
        &self,
        part: &Id,
        order: &[Id],
        solid: &Id,
        name: ryukei::name::Name,
        reader: &Id,
        maker: Option<&Id>,
    ) -> Option<Id> {
        let p = self.project.parts.get(part)?;
        let result = &self.store.results.get(part)?.1;
        let solids = crate::solid::Solids::of_order(p, order);
        let last = solids.view(solid, reader)?;
        let chain = solids.chain(solid)?;
        let has = |f: &Id| {
            result
                .output(f)
                .and_then(|o| o.solid(solid))
                .map(|b| b.body.by_name(name).is_some())
        };
        let mut had = false;
        for f in chain {
            match has(f) {
                Some(true) => had = true,
                Some(false) if had || maker == Some(f) => return Some(f.clone()),
                _ => {}
            }
            if f == last {
                break;
            }
        }
        None
    }

    /// What the session knows of `name`, an entity `solid` of `part` no
    /// longer has as the part shows it: what it was (`was`), the feature
    /// that took it away (`removed_by`), and the names it became through
    /// the solid's journals (`candidates`, bare): what a drawing says of
    /// an annotation's entity that is gone (plan 9.C).
    pub fn explain_gone(
        &self,
        part: &Id,
        solid: &Id,
        name: &str,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut out = serde_json::Map::new();
        let Some(n) = crate::doc::reference::parse_name(name) else {
            return out;
        };
        if let Some(w) = self
            .known
            .get(&(part.clone(), solid.clone()))
            .and_then(|k| k.get(&n))
        {
            out.insert("was".into(), w.to_json());
        }
        if let Some(by) = self.removed_from(part, solid, name) {
            out.insert("removed_by".into(), serde_json::json!(by));
        }
        let Some(p) = self.project.parts.get(part) else {
            return out;
        };
        let order = p.order().to_vec();
        if let Some(tip) = crate::solid::Solids::of_order(p, &order)
            .chain(solid)
            .and_then(|c| c.last().cloned())
        {
            let c = self.candidates(part, &order, solid, n, &tip);
            if !c.is_empty() {
                out.insert(
                    "candidates".into(),
                    serde_json::json!(c.iter().map(ToString::to_string).collect::<Vec<_>>()),
                );
            }
        }
        out
    }

    /// The feature of `solid`'s whole chain that left it without the
    /// entity `name` after the feature before it had it, or the feature
    /// that made it (as this session last saw the name) when its own
    /// result lacks it, in the cached rebuild: what took away a face an
    /// appearance entry names.
    pub fn removed_from(&self, part: &Id, solid: &Id, name: &str) -> Option<Id> {
        let n = crate::doc::reference::parse_name(name)?;
        let maker = self
            .known
            .get(&(part.clone(), solid.clone()))
            .and_then(|k| k.get(&n))
            .and_then(|w| w.from.as_ref()?["feature"].as_str())
            .and_then(|f| Id::parse(f, "feature").ok());
        let p = self.project.parts.get(part)?;
        let result = &self.store.results.get(part)?.1;
        let solids = crate::solid::Solids::of(p);
        let mut had = false;
        for f in solids.chain(solid)? {
            match result
                .output(f)
                .and_then(|o| o.solid(solid))
                .map(|b| b.body.by_name(n).is_some())
            {
                Some(true) => had = true,
                Some(false) if had || maker.as_ref() == Some(f) => return Some(f.clone()),
                _ => {}
            }
        }
        None
    }

    /// Takes what the revisions' sessions have learnt of names, keeping
    /// what this session knows of a name both saw: a merge's sides built
    /// names its result has lost.
    pub(crate) fn learn_from_revisions(&mut self) {
        for (_, r) in &self.revisions {
            for (key, names) in &r.known {
                let known = self.known.entry(key.clone()).or_default();
                let had = known.len();
                for (name, was) in names {
                    known.entry(*name).or_insert_with(|| was.clone());
                }
                self.names += (known.len() - had) as u64;
            }
        }
    }

    /// Notes what every name is, by solid, a later name over an earlier:
    /// a solid learnt for the first time takes its names whole.
    fn learn_names(&mut self, names: Vec<Name>) {
        use std::collections::btree_map::Entry;
        for (key, learnt) in names {
            match self.known.entry(key) {
                Entry::Vacant(v) => {
                    self.names += v.insert(learnt.into_iter().collect()).len() as u64;
                }
                Entry::Occupied(mut o) => {
                    let had = o.get().len();
                    o.get_mut().extend(learnt);
                    self.names += (o.get().len() - had) as u64;
                }
            }
        }
    }
}

/// What a name was, as a session learnt it: its kind and, where known,
/// where it came from, shared with its body's origins. Held as JSON, each
/// took about 1.6 KB; a project of 10,000 parts has millions.
#[derive(Clone, Debug)]
pub struct Known {
    kind: &'static str,
    from: Option<Arc<Value>>,
}

impl Known {
    /// `{kind, from}`, as `reference_unresolved`'s `was` says it.
    pub fn to_json(&self) -> Value {
        let mut was = json!({ "kind": self.kind });
        if let Some(from) = &self.from {
            was["from"] = (**from).clone();
        }
        was
    }
}

/// The names of one state of a part's solid as learnt: the part and
/// solid, and each name with what it was.
pub type Name = ((Id, Id), Vec<(ryukei::name::Name, Known)>);

/// Every name the solids of `result` (a rebuild of `part`) have, as a
/// session learns them, by state of each solid in the result's order:
/// the key once a state, not once a name, and no text made for a name to
/// find its origin (#238: a warm daemon learns millions).
pub(crate) fn names_of(part: &Id, result: &PartResult) -> Vec<Name> {
    let mut out = Vec::new();
    let solids = result
        .features
        .iter()
        .filter_map(|(_, r)| r.as_ref().ok())
        .flat_map(|o| o.solids());
    for (solid, b) in solids {
        let body = &b.body;
        let names = body
            .faces()
            .map(|f| (body.face(f).expect("live").name, "face"))
            .chain(
                body.edges()
                    .map(|e| (body.edge(e).expect("live").name, "edge")),
            )
            .chain(
                body.vertices()
                    .map(|v| (body.vertex(v).expect("live").name, "vertex")),
            );
        let mut text = [0u8; 32];
        let learnt = names
            .map(|(name, kind)| {
                use std::io::Write;
                let mut w = &mut text[..];
                write!(w, "{name}").expect("a name is 32 hex digits");
                let hex = std::str::from_utf8(&text).expect("hex");
                let from = b.origins.shared(hex).cloned();
                (name, Known { kind, from })
            })
            .collect();
        out.push(((part.clone(), solid.clone()), learnt));
    }
    out
}

/// How often a watched session checks every file: `daemon.rescan_s`, or
/// [`ryu_session::fresh::RESCAN`].
fn rescan_every() -> Duration {
    crate::config::user("daemon.rescan_s")
        .as_u64()
        .map_or(ryu_session::fresh::RESCAN, Duration::from_secs)
}

/// [`names_of`] for each of `parts`, side by side, in their order.
pub(crate) fn names_of_all(parts: &[(&Id, &PartResult)]) -> Vec<Vec<Name>> {
    use rayon::prelude::*;
    parts.par_iter().map(|(id, r)| names_of(id, r)).collect()
}

/// Whether an event's path (relative, with `/`) can matter to a project's
/// state: the root files, and anything under `parts/`, `releases/`,
/// `imports/`, `fonts/`, `annotations/` and `templates/` ([`listed`] decides which
/// files there do).
pub(crate) fn tracked(rel: &str) -> bool {
    let first = rel.split('/').next().unwrap_or_default();
    crate::doc::project::ROOT_FILES.contains(&rel)
        || first == "parts"
        || first == crate::doc::project::RELEASES
        || first == crate::doc::project::IMPORTS
        || first == crate::doc::project::FONTS
        || first == crate::doc::annotation::ANNOTATIONS
        || first == crate::doc::measure::MEASURES
        || first == crate::doc::drawing_template::TEMPLATES
}

/// Whether `rel` has the shape of a file [`listed`] gives: a root file, a
/// part's file or one a folder below it (`parts/<p>/<f>`,
/// `parts/<p>/<d>/<f>`), a release record (`releases/<p>/<f>`), and a
/// file directly in `imports/`, `fonts/`, `annotations/` or `templates/`.
pub(crate) fn tracks(rel: &str) -> bool {
    use crate::doc::project::{IMPORTS, RELEASES, ROOT_FILES};
    let p: Vec<&str> = rel.split('/').collect();
    if p.iter().any(|s| s.is_empty()) {
        return false;
    }
    match p.as_slice() {
        [f] => ROOT_FILES.contains(f),
        ["parts", _, _] | ["parts", _, _, _] => true,
        [r, _, _] => *r == RELEASES,
        [d, _] => {
            *d == IMPORTS
                || *d == crate::doc::project::FONTS
                || *d == crate::doc::annotation::ANNOTATIONS
                || *d == crate::doc::measure::MEASURES
                || *d == crate::doc::drawing_template::TEMPLATES
        }
        _ => false,
    }
}

/// What a project's session tracks, for the daemon's file events
/// (design 192's, on ryu-session's `Fresh` since ryucad 34.B): [`listed`]'s
/// files, [`tracks`]'s shapes, [`tracked`]'s events, and [`listed_at`],
/// the same structured walk from a named path.
impl ryu_session::fresh::Tracked for crate::Cad {
    const NAME: &'static str = <crate::Cad as ryu_session::Product>::NAME;

    fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
        listed(root)
    }

    fn tracks(rel: &str) -> bool {
        tracks(rel)
    }

    fn keep(rel: &str) -> bool {
        tracked(rel)
    }

    fn listed_at(root: &Path, rel: &str) -> Result<Vec<(PathBuf, fs::Metadata)>> {
        listed_at(root, rel)
    }
}

/// The project's files as the scan just read them: a part that changed is
/// loaded again without opening every file it has (issue #25: thousands of
/// opens per write). The disk adds only what no scan reads: files the
/// project doesn't track, and empty folders. A tracked file that came or
/// went since the scan is the next one's to report, and until then the
/// project and the stamps agree (#2366).
struct Held<'a> {
    root: &'a Path,
    stamps: &'a Stamps,
}

impl crate::doc::source::Source for Held<'_> {
    fn list(&self, dir: &str) -> Result<Vec<(String, crate::doc::source::Kind)>> {
        use crate::doc::source::{Folder, Kind, join};
        let mut out: BTreeMap<String, Kind> = BTreeMap::new();
        for (name, kind) in Folder(self.root).list(dir)? {
            let rel = join(dir, &name);
            let theirs = match kind {
                Kind::File => !tracks(&rel),
                Kind::Dir => !self.new_since(&rel)?,
                Kind::Other => true,
            };
            if theirs {
                out.insert(name, kind);
            }
        }
        out.extend(list_files(&self.stamps.snapshot(), dir));
        Ok(out.into_iter().collect())
    }

    fn is_dir(&self, dir: &str) -> Result<bool> {
        Ok(self.holds(dir)
            || (crate::doc::source::Folder(self.root).is_dir(dir)? && !self.new_since(dir)?))
    }

    fn read(&self, rel: &str) -> Result<Option<Vec<u8>>> {
        let path = rel
            .split('/')
            .filter(|s| !s.is_empty())
            .fold(self.root.to_path_buf(), |p, s| p.join(s));
        match self.stamps.bytes(&path) {
            Some(b) => Ok(Some(b.to_vec())),
            None if tracks(rel) => Ok(None),
            None => crate::doc::source::Folder(self.root).read(rel),
        }
    }
}

impl Held<'_> {
    /// Whether the scan read a file in the folder `dir` or below it.
    fn holds(&self, dir: &str) -> bool {
        let under = format!("{dir}/");
        let files = self.stamps.snapshot();
        let first = files.range(under.clone()..).next();
        first.is_some_and(|(p, _)| p.starts_with(&under))
    }

    /// Whether the folder `dir` came since the scan: the disk has tracked
    /// files in it, and the scan none.
    fn new_since(&self, dir: &str) -> Result<bool> {
        use crate::doc::source::{Folder, Kind, Source, join};
        if self.holds(dir) {
            return Ok(false);
        }
        let on_disk = Folder(self.root).list(dir)?;
        Ok(on_disk
            .iter()
            .any(|(name, kind)| matches!(kind, Kind::File) && tracks(&join(dir, name))))
    }
}

/// The entries of the folder `dir` among `files`, sorted by name.
fn list_files(files: &Files, dir: &str) -> Vec<(String, crate::doc::source::Kind)> {
    use crate::doc::source::Kind;
    use std::ops::Bound::{Excluded, Included, Unbounded};
    let prefix: String = dir
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| format!("{s}/"))
        .collect();
    // Each entry's first file, then on past everything under it: no
    // character falls between `/` and `0`, so `<name>0` comes after
    // every `<name>/…` and before any other name. Listing `parts`
    // walked every file of every part (107,500 at design 192's
    // benchmark, issue #235).
    let mut from: std::ops::Bound<String> = Included(prefix.clone());
    let mut out: Vec<(String, Kind)> = Vec::new();
    while let Some((path, _)) = files.range::<String, _>((from.clone(), Unbounded)).next() {
        let Some(rest) = path.strip_prefix(&prefix) else {
            break;
        };
        match rest.split_once('/') {
            Some((name, _)) => {
                out.push((name.to_owned(), Kind::Dir));
                from = Included(format!("{prefix}{name}0"));
            }
            None => {
                out.push((rest.to_owned(), Kind::File));
                from = Excluded(path.clone());
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The files as last read, without copying them: what the session reads
/// on its own while polling (release states, for `pdm.changed`).
impl crate::doc::source::Source for Session {
    fn list(&self, dir: &str) -> Result<Vec<(String, crate::doc::source::Kind)>> {
        Ok(list_files(&self.fresh.stamps().snapshot(), dir))
    }

    fn read(&self, rel: &str) -> Result<Option<Vec<u8>>> {
        let path = rel
            .split('/')
            .filter(|s| !s.is_empty())
            .fold(self.root().to_path_buf(), |p, s| p.join(s));
        Ok(self.fresh.stamps().bytes(&path).map(<[u8]>::to_vec))
    }

    fn read_shared(&self, rel: &str) -> Result<Option<Arc<[u8]>>> {
        let path = rel
            .split('/')
            .filter(|s| !s.is_empty())
            .fold(self.root().to_path_buf(), |p, s| p.join(s));
        Ok(self.fresh.stamps().shared(&path))
    }
}

/// The files a project's state depends on: the manifest, the attributes
/// that register ryucad with Git, ryupdm's settings, everything under
/// `parts/` two and three levels down, ryupdm's release records, two
/// levels under `releases/`, and the files under `imports/`.
pub fn files(root: &Path) -> Result<Vec<PathBuf>> {
    Ok(listed(root)?.into_iter().map(|(p, _)| p).collect())
}

/// [`files`], each with its metadata. A directory listing says what each
/// entry is (and on Windows gives its size and time) without opening it,
/// so checking a project costs at most one `stat` per file.
fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    let mut out = Vec::new();
    for name in crate::doc::project::ROOT_FILES {
        let path = root.join(name);
        if let Ok(m) = fs::metadata(&path)
            && m.is_file()
        {
            out.push((path, m));
        }
    }
    out.extend(parts_in(&root.join("parts"))?);
    out.extend(releases_in(&root.join(crate::doc::project::RELEASES))?);
    out.extend(files_in(&root.join(crate::doc::project::IMPORTS))?);
    out.extend(files_in(&root.join(crate::doc::project::FONTS))?);
    out.extend(files_in(&root.join(crate::doc::annotation::ANNOTATIONS))?);
    out.extend(files_in(&root.join(crate::doc::measure::MEASURES))?);
    out.extend(files_in(
        &root.join(crate::doc::drawing_template::TEMPLATES),
    )?);
    Ok(out)
}

/// The files directly in `dir`.
fn files_in(dir: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    Ok(read_dir(dir)?
        .into_iter()
        .filter(|(_, m)| m.is_file())
        .collect())
}

/// The files of every part in `parts/`, the parts' folders listed side
/// by side (#238: a full check of design 192's benchmark looks at 107,500
/// files), in order.
fn parts_in(dir: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    use rayon::prelude::*;
    let parts: Vec<PathBuf> = read_dir(dir)?
        .into_iter()
        .filter(|(_, m)| m.is_dir())
        .map(|(p, _)| p)
        .collect();
    let each: Vec<Result<Vec<(PathBuf, fs::Metadata)>>> =
        parts.par_iter().map(|p| part_in(p)).collect();
    let mut out = Vec::new();
    for files in each {
        out.extend(files?);
    }
    Ok(out)
}

/// A part's files: those in its folder and in the folders in it.
fn part_in(dir: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    let mut out = Vec::new();
    for (entry, m) in read_dir(dir)? {
        if m.is_dir() {
            out.extend(files_in(&entry)?);
        } else if m.is_file() {
            out.push((entry, m));
        }
    }
    Ok(out)
}

/// The release records in `releases/`, a folder per part.
fn releases_in(dir: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    let mut out = Vec::new();
    for (part, m) in read_dir(dir)? {
        if m.is_dir() {
            out.extend(files_in(&part)?);
        }
    }
    Ok(out)
}

/// The files [`listed`] gives at or under `rel` (relative, with `/`: a
/// path a file event named, a file or a folder, there or gone).
fn listed_at(root: &Path, rel: &str) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    use crate::doc::project::{IMPORTS, RELEASES, ROOT_FILES};
    let steps: Vec<&str> = rel.split('/').collect();
    let path = steps.iter().fold(root.to_path_buf(), |p, s| p.join(s));
    let meta = fs::metadata(&path).ok();
    let (file, dir) = (
        meta.as_ref().is_some_and(fs::Metadata::is_file),
        meta.as_ref().is_some_and(fs::Metadata::is_dir),
    );
    let one = || {
        Ok(meta
            .clone()
            .map(|m| vec![(path.clone(), m)])
            .unwrap_or_default())
    };
    match steps.as_slice() {
        [name] if ROOT_FILES.contains(name) && file => one(),
        ["parts"] => parts_in(&path),
        ["parts", _] if dir => part_in(&path),
        ["parts", _, _] if dir => files_in(&path),
        ["parts", _, _] | ["parts", _, _, _] if file => one(),
        [r] if *r == RELEASES => releases_in(&path),
        [r, _] if *r == RELEASES && dir => files_in(&path),
        [r, _, _] if *r == RELEASES && file => one(),
        [i] if *i == IMPORTS => files_in(&path),
        [i, _] if *i == IMPORTS && file => one(),
        [f] if *f == crate::doc::project::FONTS => files_in(&path),
        [f, _] if *f == crate::doc::project::FONTS && file => one(),
        [a] if *a == crate::doc::annotation::ANNOTATIONS || *a == crate::doc::measure::MEASURES => {
            files_in(&path)
        }
        [a, _]
            if (*a == crate::doc::annotation::ANNOTATIONS
                || *a == crate::doc::measure::MEASURES)
                && file =>
        {
            one()
        }
        [t] if *t == crate::doc::drawing_template::TEMPLATES => files_in(&path),
        [t, _] if *t == crate::doc::drawing_template::TEMPLATES && file => one(),
        _ => Ok(Vec::new()),
    }
}

/// `annotation_stale` as a revision's warning.
pub(crate) fn stale_warning(rev: &str, stale: &[Value]) -> Value {
    json!({
        "code": "annotation_stale",
        "message": format!(
            "{rev} is stale: {} file(s) it touches moved since it was proposed; it answers laid over them",
            stale.len()
        ),
        "files": stale,
    })
}

/// Every file's path and bytes, length-prefixed, for a revision's key.
fn canonical_files(files: &Files) -> Vec<u8> {
    let mut out = Vec::new();
    for (p, b) in files {
        out.extend((p.len() as u64).to_le_bytes());
        out.extend(p.as_bytes());
        out.extend((b.len() as u64).to_le_bytes());
        out.extend(b.iter());
    }
    out
}

/// The user's `heal.budget`, else its default.
pub fn heal_budget() -> u64 {
    crate::config::user("heal.budget")
        .as_u64()
        .unwrap_or(crate::import::DEFAULT_HEAL_BUDGET)
}

/// The user's `edit.budget`, else its default.
pub fn edit_budget() -> u64 {
    crate::config::user("edit.budget")
        .as_u64()
        .unwrap_or(crate::tweak::DEFAULT_EDIT_BUDGET)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_rescan_takes_in_every_file_at_once() {
        use crate::testing::{call, fresh};
        let (dir, mut s) = fresh();
        // Written behind the session's back, as `git switch` writes.
        let mut other = Session::open(dir.path()).unwrap();
        call(&mut other, "part.create", serde_json::json!({"part": "q"})).unwrap();
        let seen = s.rescan().unwrap();
        assert!(
            seen.iter()
                .any(|(p, c)| p == "parts/q/part.json" && *c == "created"),
            "{seen:?}"
        );
        assert!(s.project().parts.keys().any(|id| id.to_string() == "q"));
        assert!(s.rescan().unwrap().is_empty());
    }

    /// #2366: a file that comes or goes between the check and the load is
    /// the next check's to report, so the load reads what the check read.
    #[test]
    fn a_load_reads_the_files_the_check_read() {
        use crate::doc::source::Source;
        let dir = project();
        let root = dir.path();
        std::fs::create_dir(root.join("parts/empty")).unwrap();
        std::fs::write(root.join("parts/stray.txt"), "stray").unwrap();
        let fresh = Fresh::open::<crate::Cad>(root).unwrap();
        let stamps = fresh.stamps();
        let held = Held { root, stamps };
        let load = || Project::load_par(root, &held).unwrap();
        let (features, parts) = ("parts/p/features", held.list("parts").unwrap());
        let (before, listed) = (load(), held.list(features).unwrap());
        assert!(!listed.is_empty());
        // As the disk has them, while nothing moves.
        let disk = crate::doc::source::Folder(root);
        assert_eq!(parts, disk.list("parts").unwrap());
        assert_eq!(listed, disk.list(features).unwrap());

        // Away: a feature's file, then the whole part; and another part come.
        std::fs::remove_file(root.join(features).join(&listed[0].0)).unwrap();
        assert_eq!(held.list(features).unwrap(), listed);
        let revision = |p: &Project| p.parts[&id("p")].revision.clone();
        assert_eq!(revision(&load()), revision(&before));
        std::fs::rename(root.join("parts/p"), root.join("parts/q")).unwrap();
        assert_eq!(held.list("parts").unwrap(), parts);
        assert!(held.is_dir("parts/p").unwrap() && !held.is_dir("parts/q").unwrap());
        assert_eq!(held.read("parts/q/part.json").unwrap(), None);
        assert_eq!(revision(&load()), revision(&before));
        assert_eq!(load().parts.len(), before.parts.len());
    }

    /// A change the project couldn't be loaded from is loaded once it can
    /// be, and refused until then.
    #[test]
    fn a_load_that_fails_is_tried_again() {
        let dir = project();
        let mut s = Session::open(dir.path()).unwrap();
        let (manifest, away) = (dir.path().join(MANIFEST), dir.path().join("away"));
        std::fs::rename(&manifest, &away).unwrap();
        for _ in 0..2 {
            let e = s.refresh_changes().unwrap_err();
            assert_eq!(e.code, Code::ProjectNotFound);
        }
        std::fs::rename(&away, &manifest).unwrap();
        s.refresh_changes().unwrap();
        assert!(s.refresh_changes().unwrap().is_empty());
        assert!(s.project().parts.contains_key(&id("p")));
    }

    use crate::doc::files::{Manifest, Placement, Primitive, PrimitiveType};
    use crate::doc::project::{MANIFEST, feature_path, part_path, write_json};
    use crate::error::Code;
    use crate::rebuild::rebuild_part;
    use crate::units::{Quantity, Unit};

    fn id(s: &str) -> Id {
        Id::parse(s, "feature").unwrap()
    }

    fn sphere(r: &str) -> serde_json::Value {
        Feature::Primitive(Primitive {
            align: None,
            ty: PrimitiveType::Sphere,
            params: [("radius".to_owned(), Quantity::parse(r, Unit::Mm).unwrap())].into(),
            placement: Placement::identity(Unit::Mm),
            combine: crate::doc::solid::Combine::NEW,
        })
        .to_json()
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_json(&root.join(MANIFEST), &Manifest::new(Unit::Mm).to_json()).unwrap();
        write_json(
            &part_path(root, &id("p")),
            &PartFile::new(vec![id("a")]).to_json(),
        )
        .unwrap();
        write_json(&feature_path(root, &id("p"), &id("a")), &sphere("1 mm")).unwrap();
        dir
    }

    /// #2587: whichever request it is, its first file changed on disk is
    /// where a cancel stops counting; a capture changes none.
    #[test]
    fn a_change_on_disk_marks_the_request_as_writing() {
        let dir = project();
        let f = feature_path(dir.path(), &id("p"), &id("a"));
        let marked = |s: &mut Session, change: &dyn Fn(&mut Session)| {
            let writing = ryu_session::interrupt::local_flag();
            let job = Job::new("t", "agent", "x", ryu_session::interrupt::local_flag());
            s.set_job(job.with_writing(writing.clone()));
            change(s);
            writing.load(std::sync::atomic::Ordering::SeqCst)
        };
        let write = |s: &mut Session| s.write_json(&f, &sphere("7 mm")).unwrap();
        let remove = |s: &mut Session| s.remove_file(&f).unwrap();
        let mut s = Session::open(dir.path()).unwrap();
        let mut c = s.capturing(s.snapshot()).unwrap();
        assert!(!marked(&mut c, &write) && !marked(&mut c, &remove));
        assert!(marked(&mut s, &write) && marked(&mut s, &remove));
    }

    #[test]
    fn a_capture_session_keeps_writes_and_reads_them_back() {
        let dir = project();
        let root = dir.path();
        let s = Session::open(root).unwrap();
        let before = std::fs::read_dir(root.join("parts/p/features"))
            .unwrap()
            .count();
        let mut c = s.capturing(s.snapshot()).unwrap();
        let f = feature_path(root, &id("p"), &id("a"));
        c.write_json(&f, &sphere("7 mm")).unwrap();
        let made = root.join("parts/p/features/n.json");
        c.write_json(&made, &sphere("2 mm")).unwrap();
        // Read back before and after the reload, from the capture alone.
        assert_eq!(
            c.read_file(&made).as_deref(),
            Some(crate::doc::canonical::to_string(&sphere("2 mm")).as_bytes())
        );
        c.reload().unwrap();
        assert!(c.snapshot().contains_key("parts/p/features/n.json"));
        c.remove_file(&made).unwrap();
        c.reload().unwrap();
        assert!(!c.snapshot().contains_key("parts/p/features/n.json"));
        let w = c.captured();
        assert_eq!(w["parts/p/features/n.json"], None);
        assert_eq!(
            w["parts/p/features/a.json"].as_deref(),
            Some(crate::doc::canonical::to_string(&sphere("7 mm")).as_bytes())
        );
        // Nothing reached the folder.
        assert_eq!(
            std::fs::read_dir(root.join("parts/p/features"))
                .unwrap()
                .count(),
            before
        );
        assert!(!made.exists());
        assert_ne!(
            std::fs::read(&f).unwrap(),
            w["parts/p/features/a.json"].as_deref().unwrap()
        );
        // The project the capture read changed with it.
        assert_ne!(
            c.project().part(&id("p")).unwrap().revision,
            s.project().part(&id("p")).unwrap().revision
        );
    }

    #[test]
    fn annotations_are_tracked_but_in_no_revision() {
        let dir = project();
        let root = dir.path();
        let mut s = Session::open(root).unwrap();
        let before = (
            crate::config::project_revision(s.root()).unwrap(),
            s.project().part(&id("p")).unwrap().revision.clone(),
        );
        let at = root.join("annotations/k3v7q2m7xa.json");
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, b"{}\n").unwrap();
        let changes = s.refresh_changes().unwrap();
        assert_eq!(
            changes,
            vec![("annotations/k3v7q2m7xa.json".to_owned(), "created")]
        );
        assert!(s.snapshot().contains_key("annotations/k3v7q2m7xa.json"));
        let after = (
            crate::config::project_revision(s.root()).unwrap(),
            s.project().part(&id("p")).unwrap().revision.clone(),
        );
        assert_eq!(before, after);
        std::fs::remove_file(&at).unwrap();
        assert_eq!(s.refresh_changes().unwrap()[0].1, "deleted");
    }

    #[test]
    fn measures_are_tracked_but_in_no_revision() {
        let dir = project();
        let root = dir.path();
        let mut s = Session::open(root).unwrap();
        let before = (
            crate::config::project_revision(s.root()).unwrap(),
            s.project().part(&id("p")).unwrap().revision.clone(),
        );
        let at = root.join("measures/k3v7q2m7xa.json");
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, b"{}\n").unwrap();
        let changes = s.refresh_changes().unwrap();
        assert_eq!(
            changes,
            vec![("measures/k3v7q2m7xa.json".to_owned(), "created")]
        );
        assert!(s.snapshot().contains_key("measures/k3v7q2m7xa.json"));
        let after = (
            crate::config::project_revision(s.root()).unwrap(),
            s.project().part(&id("p")).unwrap().revision.clone(),
        );
        assert_eq!(before, after);
        std::fs::remove_file(&at).unwrap();
        assert_eq!(s.refresh_changes().unwrap()[0].1, "deleted");
    }

    #[test]
    fn cycles_are_found_again_only_when_the_instances_change() {
        use crate::testing::{call, fresh};
        let (_dir, mut s) = fresh();
        for p in ["a", "b"] {
            call(&mut s, "part.create", serde_json::json!({"part": p})).unwrap();
            call(
                &mut s,
                "feature.add",
                serde_json::json!({"part": p, "type": "box", "id": "x",
                                   "params": {"x": 1, "y": 2, "z": 3}}),
            )
            .unwrap();
        }
        call(
            &mut s,
            "part.create",
            serde_json::json!({"part": "asm", "kind": "assembly"}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            serde_json::json!({"part": "asm", "type": "instance", "id": "i", "of": "a"}),
        )
        .unwrap();
        let asm = Id::parse("asm", "part").unwrap();
        s.rebuilt(&asm).unwrap();
        let first = Arc::clone(&s.cycles.as_ref().unwrap().2);
        // A part's own feature changes: the same cycles.
        call(
            &mut s,
            "feature.edit",
            serde_json::json!({"part": "a", "id": "x", "params": {"x": 4}}),
        )
        .unwrap();
        s.rebuilt(&asm).unwrap();
        assert!(Arc::ptr_eq(&first, &s.cycles.as_ref().unwrap().2), "kept");
        // An instance more: found again.
        call(
            &mut s,
            "feature.add",
            serde_json::json!({"part": "asm", "type": "instance", "id": "j", "of": "b"}),
        )
        .unwrap();
        s.rebuilt(&asm).unwrap();
        assert!(
            !Arc::ptr_eq(&first, &s.cycles.as_ref().unwrap().2),
            "found again"
        );
    }

    #[test]
    fn a_session_lists_folders_as_the_disk_would() {
        use crate::doc::source::{Kind, Source};
        let dir = project();
        let root = dir.path();
        // Names that sort either side of `p` by bytes and by components.
        for p in ["p-2", "pa", "p0"] {
            write_json(&part_path(root, &id(p)), &PartFile::new(vec![]).to_json()).unwrap();
        }
        let s = Session::open(root).unwrap();
        let names = |dir: &str| s.list(dir).unwrap();
        assert_eq!(
            names("parts"),
            [
                ("p".to_owned(), Kind::Dir),
                ("p-2".to_owned(), Kind::Dir),
                ("p0".to_owned(), Kind::Dir),
                ("pa".to_owned(), Kind::Dir),
            ]
        );
        assert_eq!(
            names("parts/p"),
            [
                ("features".to_owned(), Kind::Dir),
                ("part.json".to_owned(), Kind::File),
            ]
        );
        assert_eq!(
            names("parts/p/features"),
            [("a.json".to_owned(), Kind::File)]
        );
        assert!(names("parts/q").is_empty());
    }

    fn radius(s: &mut Session) -> f64 {
        let p = s.project().part(&id("p")).unwrap();
        p.features[&id("a")]
            .as_ref()
            .unwrap()
            .primitive()
            .unwrap()
            .meters("radius")
    }

    #[test]
    fn snapshots_and_dry_runs_share_what_they_dont_change() {
        let bytes = crate::import::tests::occt("box_ap214.stp");
        let (_dir, s) = crate::import::tests::with_import(&bytes, Some(("part 2", "part 2")));
        let path = "imports/f.step";
        let snap = s.snapshot();
        assert!(Arc::ptr_eq(&snap[path], &s.files()[path]), "not copied");
        // A dry run over one changed feature file holds the very bytes.
        let writes = BTreeMap::from([("parts/p/features/x.json".to_owned(), Some(b"{}".to_vec()))]);
        let proposed = s.proposed(&writes).unwrap();
        assert!(Arc::ptr_eq(&snap[path], &proposed.snapshot()[path]));
        let file = &proposed.project().imports[path];
        assert!(
            Arc::ptr_eq(&snap[path], &file.bytes),
            "loaded without a copy"
        );
    }

    #[test]
    fn sees_external_edits_even_within_the_same_tick() {
        let dir = project();
        let mut s = Session::open(dir.path()).unwrap();
        assert!(!s.refresh().unwrap());
        // Same size, written immediately: only the content hash can tell.
        write_json(
            &feature_path(dir.path(), &id("p"), &id("a")),
            &sphere("2 mm"),
        )
        .unwrap();
        assert!(s.refresh().unwrap());
        assert_eq!(radius(&mut s), 0.002);
        assert!(!s.refresh().unwrap());
    }

    /// Changes every kind of file a project has, and some it doesn't, and
    /// what a session should say changed.
    fn change_everything(root: &Path) -> Vec<(String, &'static str)> {
        write_json(&feature_path(root, &id("p"), &id("a")), &sphere("2 mm")).unwrap();
        write_json(&feature_path(root, &id("p"), &id("b")), &sphere("1 mm")).unwrap();
        fs::remove_file(root.join("parts/p/part.json")).unwrap();
        fs::write(root.join("ryupdm.json"), "{}").unwrap();
        fs::write(root.join("parts/p/properties.json"), "{}").unwrap();
        // Release records, two levels down; nothing else under releases/.
        fs::create_dir_all(root.join("releases/p/deeper")).unwrap();
        fs::write(root.join("releases/p/A.json"), "{}").unwrap();
        fs::write(root.join("releases/p/deeper/x.json"), "{}").unwrap();
        fs::write(root.join("releases/top.json"), "{}").unwrap();
        fs::write(root.join("notes.txt"), "not the project's").unwrap();
        vec![
            ("parts/p/features/a.json".to_owned(), "modified"),
            ("parts/p/features/b.json".to_owned(), "created"),
            ("parts/p/part.json".to_owned(), "deleted"),
            ("parts/p/properties.json".to_owned(), "created"),
            ("releases/p/A.json".to_owned(), "created"),
            ("ryupdm.json".to_owned(), "created"),
        ]
    }

    #[test]
    fn a_watched_session_sees_what_a_scan_does() {
        let dir = project();
        let marks = tempfile::tempdir().unwrap();
        let mut s = Session::open(dir.path())
            .unwrap()
            .with_watch(&marks.path().join("m"));
        // The first check is whole, as the watch just started.
        assert!(s.refresh_changes().unwrap().is_empty());
        let want = change_everything(dir.path());
        assert_eq!(s.refresh_changes().unwrap(), want);
        let path = feature_path(dir.path(), &id("p"), &id("a"));
        for k in 0..50 {
            write_json(&path, &sphere(&format!("{} mm", 3 + k))).unwrap();
            assert_eq!(
                s.refresh_changes().unwrap(),
                [("parts/p/features/a.json".to_owned(), "modified")],
                "{k}"
            );
            assert_eq!(radius(&mut s), (3 + k) as f64 * 1e-3);
        }
        // A part folder gone and back, as a checkout swaps it.
        let part = dir.path().join("parts/p");
        let kept = tempfile::tempdir().unwrap();
        fs::rename(&part, kept.path().join("p")).unwrap();
        let gone = s.refresh_changes().unwrap();
        assert!(gone.iter().all(|(_, c)| *c == "deleted"), "{gone:?}");
        fs::rename(kept.path().join("p"), &part).unwrap();
        let back = s.refresh_changes().unwrap();
        assert_eq!(back.len(), gone.len(), "{back:?}");
        let w = s.watch_status().unwrap();
        assert_eq!(
            (w["watching"].clone(), w["full_checks"].clone()),
            (json!(true), json!(1))
        );
        assert_eq!(w["missed"], 0);
        assert!(w["narrowed_checks"].as_u64().unwrap() >= 53, "{w}");
    }

    #[test]
    fn a_session_told_not_to_watch_checks_every_file() {
        let dir = project();
        let mut s = Session::open(dir.path())
            .unwrap()
            .watched(Err(format!("{NO_WATCH_VAR} is set")));
        let want = change_everything(dir.path());
        assert_eq!(s.refresh_changes().unwrap(), want);
        let w = s.watch_status().unwrap();
        assert_eq!(w["watching"], false);
        assert_eq!(w["unavailable"], "RYUCAD_NO_WATCH is set");
        // The variable `Fresh` reads is the one ryucad has always named.
        assert_eq!(
            NO_WATCH_VAR,
            ryu_session::fresh::no_watch_var(<crate::Cad as ryu_session::Product>::NAME)
        );
    }

    #[test]
    fn tracks_and_keep_agree_with_what_a_session_lists() {
        use crate::doc::annotation::ANNOTATIONS;
        use crate::doc::drawing_template::TEMPLATES;
        let dir = project();
        let root = dir.path();
        let mut rels: Vec<String> = [
            "ryupdm.json",
            "parts/p/properties.json",
            "releases/p/A.json",
            "imports/x.step",
            "fonts/f.ttf",
            // Not listed.
            "README.md",
            "parts/x.json",
            "parts/p/a/b/c.json",
            "releases/x.json",
            "imports/d/x.step",
            "fonts/d/f.ttf",
            "other/z.json",
        ]
        .map(String::from)
        .to_vec();
        rels.push(format!("{ANNOTATIONS}/a.json"));
        rels.push("measures/m.json".to_owned());
        rels.push(format!("{TEMPLATES}/t.json"));
        for rel in &rels {
            let p = rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "x").unwrap();
        }
        assert_eq!(
            ryu_session::fresh::disagreements::<crate::Cad>(root).unwrap(),
            Vec::<String>::new()
        );
        for (rel, want) in [
            ("parts/p/features/a.json", true),
            ("parts/p/a/b/c.json", false),
            ("releases/x.json", false),
            ("imports/d/x.step", false),
            ("fonts/f.ttf", true),
            ("fonts/d/f.ttf", false),
        ] {
            assert_eq!(tracks(rel), want, "{rel}");
        }
    }

    #[test]
    fn says_which_files_changed() {
        let dir = project();
        let mut s = Session::open(dir.path()).unwrap();
        let want = change_everything(dir.path());
        assert_eq!(s.refresh_changes().unwrap(), want);
        assert!(s.snapshot().contains_key("releases/p/A.json"));
        // Read in place, the session lists and reads as its snapshot does.
        use crate::doc::source::Source;
        let snap = s.snapshot();
        for dir in ["", "parts", "parts/p", "releases", "releases/p", "nowhere"] {
            assert_eq!(s.list(dir).unwrap(), snap.list(dir).unwrap(), "{dir}");
        }
        assert_eq!(s.read("releases/p/A.json").unwrap(), Some(b"{}".to_vec()));
        assert_eq!(s.read("parts/p/part.json").unwrap(), None);
    }

    #[test]
    fn touching_without_changing_reloads_nothing() {
        let dir = project();
        let mut s = Session::open(dir.path()).unwrap();
        let path = feature_path(dir.path(), &id("p"), &id("a"));
        let text = fs::read(&path).unwrap();
        fs::write(&path, &text).unwrap();
        assert!(!s.refresh().unwrap());
    }

    #[test]
    fn a_part_reloaded_from_held_bytes_is_as_loaded_from_disk() {
        let dir = project();
        let root = dir.path();
        let mut s = Session::open(root).unwrap();
        let same = |s: &Session| {
            assert_eq!(
                format!("{:?}", s.project()),
                format!("{:?}", Project::load(root).unwrap())
            );
        };
        // An edit, a new feature, a broken one and a stray in one part.
        write_json(&feature_path(root, &id("p"), &id("a")), &sphere("3 mm")).unwrap();
        write_json(&feature_path(root, &id("p"), &id("z")), &sphere("4 mm")).unwrap();
        fs::write(feature_path(root, &id("p"), &id("y")), "{ nope").unwrap();
        fs::write(root.join("parts/p/notes.txt"), "hi").unwrap();
        assert!(s.refresh().unwrap());
        same(&s);
        // The manifest, which every part reads.
        write_json(
            &root.join(crate::doc::project::MANIFEST),
            &crate::doc::files::Manifest::new(Unit::In).to_json(),
        )
        .unwrap();
        assert!(s.refresh().unwrap());
        same(&s);
    }

    #[test]
    fn sees_files_added_and_removed() {
        let dir = project();
        let mut s = Session::open(dir.path()).unwrap();
        write_json(
            &part_path(dir.path(), &id("q")),
            &PartFile::new(vec![]).to_json(),
        )
        .unwrap();
        assert!(s.refresh().unwrap());
        assert!(s.project().parts.contains_key(&id("q")));
        fs::remove_dir_all(dir.path().join("parts/q")).unwrap();
        assert!(s.refresh().unwrap());
        assert!(!s.project().parts.contains_key(&id("q")));
    }

    #[test]
    fn rebuilds_are_cached_by_revision() {
        let dir = project();
        let mut s = Session::open(dir.path()).unwrap();
        let h1 = s.rebuilt(&id("p")).unwrap().hash.clone();
        let ptr1 = s.rebuilt(&id("p")).unwrap() as *const PartResult;
        let ptr2 = s.rebuilt(&id("p")).unwrap() as *const PartResult;
        assert_eq!(ptr1, ptr2);
        write_json(
            &feature_path(dir.path(), &id("p"), &id("a")),
            &sphere("3 mm"),
        )
        .unwrap();
        s.refresh().unwrap();
        assert_ne!(s.rebuilt(&id("p")).unwrap().hash, h1);
    }

    #[test]
    fn only_what_a_change_touches_is_rebuilt() {
        use crate::testing::{call, fresh};
        use serde_json::json;
        let (_dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "param.set",
            json!({"part": "p", "parameters": {"r": "2 mm", "w": "20 mm"}}),
        )
        .unwrap();
        for f in [
            json!({"type": "box", "id": "b", "params": {"x": "w", "y": 10, "z": 5}}),
            json!({"type": "sphere", "id": "c", "params": {"radius": "r"}}),
            json!({"type": "sketch", "id": "s"}),
        ] {
            let mut f = f;
            f["part"] = json!("p");
            call(&mut s, "feature.add", f).unwrap();
        }
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": crate::sketch::tests::rectangle_ops()}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "extrude", "id": "e", "sketch": "s",
                   "extent": {"length": "w"}}),
        )
        .unwrap();
        let built = |s: &mut Session| -> Vec<String> {
            let full = rebuild_part(s.project().part(&id("p")).unwrap()).hash;
            let r = s.rebuilt(&id("p")).unwrap();
            // Reusing changes nothing.
            assert_eq!(r.hash, full);
            r.built.iter().map(|i| i.to_string()).collect()
        };
        built(&mut s);
        let edit = |s: &mut Session, method: &str, params: serde_json::Value| {
            let mut params = params;
            params["part"] = json!("p");
            call(s, method, params).unwrap();
            built(s)
        };
        assert_eq!(
            edit(
                &mut s,
                "feature.edit",
                json!({"id": "c", "params": {"radius": 3}})
            ),
            ["c"]
        );
        // w is read by the box and the extrude, not the sketch.
        assert_eq!(
            edit(&mut s, "param.set", json!({"parameters": {"w": "25 mm"}})),
            ["b", "e"]
        );
        // The sketch changes, and so does the extrude made from it.
        assert_eq!(
            edit(
                &mut s,
                "sketch.edit",
                json!({"sketch": "s", "ops": [{"op": "set", "id": "width", "value": "30 mm"}]}),
            ),
            ["s", "e"]
        );
        // Nothing changes: nothing is built.
        assert_eq!(
            edit(&mut s, "param.set", json!({"parameters": {"r": "3 mm"}})),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_change_in_one_part_leaves_the_others() {
        let dir = project();
        let root = dir.path();
        write_json(
            &part_path(root, &id("q")),
            &PartFile::new(vec![id("a")]).to_json(),
        )
        .unwrap();
        write_json(&feature_path(root, &id("q"), &id("a")), &sphere("1 mm")).unwrap();
        let mut s = Session::open(root).unwrap();
        let p = s.rebuilt(&id("p")).unwrap() as *const PartResult;
        write_json(&feature_path(root, &id("q"), &id("a")), &sphere("4 mm")).unwrap();
        assert!(s.refresh().unwrap());
        assert_eq!(s.rebuilt(&id("p")).unwrap() as *const PartResult, p);
        let fresh = Project::load(root).unwrap();
        assert_eq!(format!("{:?}", s.project()), format!("{fresh:?}"));
        // What the session wrote itself is in its snapshot once it reloads.
        write_json(&feature_path(root, &id("p"), &id("a")), &sphere("5 mm")).unwrap();
        s.reload().unwrap();
        assert_eq!(
            s.snapshot()["parts/p/features/a.json"][..],
            fs::read(feature_path(root, &id("p"), &id("a"))).unwrap()
        );
        assert_eq!(s.snapshot(), crate::activity::snapshot(root).unwrap());
    }

    #[test]
    fn any_revision_rebuilds_from_its_own_files() {
        use crate::git::tests::git;
        use crate::testing::call;
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        crate::server::init(&root, None).unwrap();
        let mut s = Session::open(&root).unwrap();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        let sphere = |s: &mut Session, r: u32| {
            call(
                s,
                "feature.add",
                json!({"part": "p", "type": "sphere", "id": format!("s{r}"), "params": {"radius": r}}),
            )
            .unwrap();
        };
        let mut hashes = Vec::new();
        for r in 1..=6 {
            sphere(&mut s, r);
            git(&root, &["add", "."]);
            git(&root, &["commit", "-q", "-m", &format!("sphere {r}")]);
            hashes.push(
                call(&mut s, "rebuild", json!({"part": "p"})).unwrap()["parts"][0]["hash"].clone(),
            );
        }
        // Uncommitted: one more.
        sphere(&mut s, 7);
        let at = |s: &mut Session, rev: &str| call(s, "rebuild", json!({"part": "p", "rev": rev}));
        let head = at(&mut s, "HEAD~2").unwrap();
        assert_eq!(head["parts"][0]["hash"], hashes[3]);
        let commit = head["commit"].as_str().unwrap().to_owned();
        assert_eq!(commit.len(), 40);
        assert_eq!(at(&mut s, &commit).unwrap()["parts"][0]["hash"], hashes[3]);
        assert_eq!(
            at(&mut s, "working").unwrap(),
            call(&mut s, "rebuild", json!({"part": "p"})).unwrap()
        );
        // A revision starts from the working files' results: HEAD differs
        // from them only by the uncommitted sphere, so nothing is built.
        let (_, h) = s.at(Some("HEAD")).unwrap();
        assert!(h.rebuilt(&id("p")).unwrap().built.is_empty());
        // Inspect and meshes read the revision too; s5 didn't exist then.
        let v = call(&mut s, "inspect", json!({"part": "p", "rev": "HEAD~3"})).unwrap();
        assert_eq!(v["bodies"].as_array().unwrap().len(), 3);
        assert_eq!(
            v["commit"],
            call(&mut s, "rebuild", json!({"rev": "HEAD~3"})).unwrap()["commit"]
        );
        let m = call(
            &mut s,
            "mesh.get",
            json!({"part": "p", "rev": "HEAD~3", "quality": "coarse"}),
        )
        .unwrap();
        assert_eq!(m["bodies"].as_array().unwrap().len(), 3);
        let e = call(
            &mut s,
            "inspect",
            json!({"part": "p", "feature": "s5", "rev": "HEAD~3"}),
        )
        .unwrap_err();
        assert_eq!(
            (e.code, &e.details["commit"]),
            (Code::NotFound, &v["commit"])
        );
        // A few revisions are kept, most recently used first.
        for r in ["HEAD~5", "HEAD~4", "HEAD~3", "HEAD~2", "HEAD~1"] {
            at(&mut s, r).unwrap();
        }
        assert_eq!(s.revisions.len(), REVISIONS);
        // A revision's session never reads the disk.
        fs::remove_file(root.join("parts/p/features/s1.json")).unwrap();
        assert_eq!(at(&mut s, "HEAD~1").unwrap()["parts"][0]["hash"], hashes[4]);
        let e = at(&mut s, "nowhere").unwrap_err();
        assert_eq!(e.code, Code::RevNotFound);
        let (outside, mut t) = crate::testing::fresh();
        let e = call(&mut t, "rebuild", json!({"rev": "HEAD"})).unwrap_err();
        assert_eq!(e.code, Code::NotAGitRepo);
        drop(outside);
    }

    #[test]
    fn another_worktrees_working_files_read_as_a_revision() {
        use crate::git::tests::git;
        use crate::testing::call;
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("main");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        crate::server::init(&root, None).unwrap();
        let mut s = Session::open(&root).unwrap();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        let sphere = json!({"part": "p", "type": "sphere", "id": "s", "params": {"radius": 1}});
        call(&mut s, "feature.add", sphere).unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "a sphere"]);
        let wt = dir.path().join("arm");
        git(
            &root,
            &["worktree", "add", "-q", "-b", "arm", wt.to_str().unwrap()],
        );
        let wt = wt.canonicalize().unwrap();
        // Another agent's uncommitted edit, in its own worktree.
        let mut other = Session::open(&wt).unwrap();
        let edit = |o: &mut Session, r: u32| {
            call(
                o,
                "feature.edit",
                json!({"part": "p", "id": "s", "params": {"radius": r}}),
            )
            .unwrap();
            call(o, "rebuild", json!({"part": "p"})).unwrap()["parts"][0]["hash"].clone()
        };
        let two = edit(&mut other, 2);
        let rev = format!("{WORKTREE}{}", wt.display());
        let at = |s: &mut Session, rev: &str| call(s, "rebuild", json!({"part": "p", "rev": rev}));
        let v = at(&mut s, &rev).unwrap();
        assert_eq!(v["parts"][0]["hash"], two);
        assert_eq!(v.get("commit"), None);
        // The diff names it, with its branch and head.
        let d = call(&mut s, "diff", json!({"from": "working", "to": rev})).unwrap();
        assert_eq!(
            d["to"]["worktree"],
            json!(crate::doc::project::plain(wt.clone()))
        );
        assert_eq!(d["to"]["branch"], "arm");
        assert_eq!(d["to"]["head"].as_str().unwrap().len(), 40);
        assert_eq!(d["parts"]["p"]["features"]["s"]["status"], "changed");
        // It follows the other worktree's files, keeping one session for it.
        let three = edit(&mut other, 3);
        assert_eq!(at(&mut s, &rev).unwrap()["parts"][0]["hash"], three);
        let kept = s
            .revisions
            .iter()
            .filter(|(k, _)| k.starts_with(WORKTREE))
            .count();
        assert_eq!(kept, 1);
        // The project folder or the work tree names it; this worktree's
        // own is the working files.
        assert_eq!(
            at(&mut s, &format!("{WORKTREE}{}", root.display())).unwrap(),
            call(&mut s, "rebuild", json!({"part": "p"})).unwrap()
        );
        let e = at(&mut s, &format!("{WORKTREE}{}", dir.path().display())).unwrap_err();
        assert_eq!(e.code, Code::WorktreeNotFound);
        let e = at(&mut s, "worktree:arm").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn a_vanished_manifest_is_an_error() {
        let dir = project();
        let mut s = Session::open(dir.path()).unwrap();
        fs::remove_file(dir.path().join(MANIFEST)).unwrap();
        assert!(s.refresh().is_err());
    }

    /// The rules ryucad 27.E moves into `Caches`, as main had them: a
    /// change of files, a new budget and a trim let nothing that is kept
    /// by content go (only the store's rebuilds), and a session over other
    /// files starts from its owner's verdicts with meshes of its own.
    mod cache_rules {
        use super::*;
        use crate::config::tests::with_config;
        use crate::testing::{call, with_part};
        use serde_json::json;

        /// Part `p` with spheres `a` and `b`, both meshed.
        fn two_spheres() -> (tempfile::TempDir, Session) {
            let (dir, mut s) = with_part();
            for (id, r) in [("a", 1), ("b", 2)] {
                call(
                    &mut s,
                    "feature.add",
                    json!({"part": "p", "type": "sphere", "id": id, "params": {"radius": r}}),
                )
                .unwrap();
            }
            call(
                &mut s,
                "mesh.get",
                json!({"part": "p", "quality": "coarse"}),
            )
            .unwrap();
            (dir, s)
        }

        fn p() -> Id {
            crate::part::part_id("p").unwrap()
        }

        #[test]
        fn a_change_of_files_keeps_what_is_kept_by_content() {
            with_config(|_| {
                let (dir, mut s) = two_spheres();
                assert_eq!(s.caches().meshes().len(), 2);
                let epoch = s.epoch();
                // Behind the session's back, as an editor writes.
                let mut other = Session::open(dir.path()).unwrap();
                call(
                    &mut other,
                    "feature.edit",
                    json!({"part": "p", "id": "a", "params": {"radius": 3}}),
                )
                .unwrap();
                assert!(s.refresh().unwrap());
                assert!(s.epoch() > epoch);
                assert_eq!(
                    s.caches().meshes().len(),
                    2,
                    "a change of files let a mesh go"
                );
                assert!(s.cached(&p()).is_none(), "the stale rebuild stayed");
            });
        }

        #[test]
        fn a_new_budget_keeps_what_is_kept_by_content() {
            with_config(|_| {
                let (_dir, mut s) = two_spheres();
                assert!(s.cached(&p()).is_some());
                s.set_heal_budget(s.heal_budget + 1);
                assert_eq!(s.caches().meshes().len(), 2, "a new budget let a mesh go");
                assert!(s.cached(&p()).is_none(), "the rebuild stayed");
            });
        }

        #[test]
        fn a_trim_keeps_what_is_kept_by_content() {
            with_config(|_| {
                let (_dir, s) = with_part();
                let mut s = s.with_budget(1);
                for (id, r) in [("a", 1), ("b", 2)] {
                    call(
                        &mut s,
                        "feature.add",
                        json!({"part": "p", "type": "sphere", "id": id, "params": {"radius": r}}),
                    )
                    .unwrap();
                }
                call(
                    &mut s,
                    "mesh.get",
                    json!({"part": "p", "quality": "coarse"}),
                )
                .unwrap();
                let meshes = s.caches().meshes().len();
                assert!(meshes > 0);
                s.trim();
                assert_eq!(s.caches().meshes().len(), meshes, "a trim let a mesh go");
                assert!(s.cached(&p()).is_none(), "the trim kept the rebuild");
            });
        }

        #[test]
        fn a_session_over_other_files_starts_from_its_owners_verdicts() {
            with_config(|_| {
                let (_dir, mut s) = two_spheres();
                call(&mut s, "blends.get", json!({"part": "p", "solid": "a"})).unwrap();
                let blends = s.caches().blends().len();
                assert!(blends > 0);
                let r = s.over(s.snapshot()).unwrap();
                assert_eq!(
                    r.caches().blends().len(),
                    blends,
                    "the verdicts weren't shared"
                );
                assert_eq!(r.caches().meshes().len(), 0, "a revision meshes afresh");
                assert!(!r.caches().has_state());
            });
        }
    }

    /// The lines of `src`'s struct at `head` that show a field.
    fn shown_fields<'a>(file: &str, src: &'a str, head: &str) -> Vec<&'a str> {
        let start = src.find(head).unwrap_or_else(|| panic!("{file}: no{head}"));
        let body = &src[start..];
        let body = &body[..body
            .find("\n}\n")
            .expect("a struct ends at a column-0 brace")];
        body.lines()
            .filter(|l| l.starts_with("    pub"))
            .map(str::trim)
            .collect()
    }

    /// `Session` and `Caches` show no field (ryucad 27.E): other modules
    /// reach what they mean to through their methods.
    #[test]
    fn the_session_and_its_caches_show_no_field() {
        let shown = shown_fields(
            "session/caches.rs",
            include_str!("session/caches.rs"),
            "\npub struct Caches {",
        );
        assert!(
            shown.is_empty(),
            "session/caches.rs: fields other modules reach: {shown:?}"
        );
        let shown = shown_fields(
            "session.rs",
            include_str!("session.rs"),
            "\npub struct Session {",
        );
        assert!(
            shown.is_empty(),
            "session.rs: fields other modules reach: {shown:?}"
        );
    }
}
