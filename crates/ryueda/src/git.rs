//! ryueda's projects in Git: its layout for `ryu-git`, and a project at
//! any revision, read from Git's objects and never from the disk, its
//! library aliases resolved inside the repository at that commit.

use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::library;
use crate::project::{MANIFEST, Manifest, ProjectKind, ROOT_FILES, STYLE, path_ok};
use crate::source::join;
use ryu_session::fresh::Files;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// The folders a project is made of, below its root: what a revision
/// read from Git holds (`check --rev`, `diff --from`, release results).
pub const FOLDERS: [&str; 14] = [
    crate::conn::DESIGNS,
    crate::conn::RAILS,
    crate::conn::CLASSES,
    crate::conn::BLOCKS,
    library::DIR,
    crate::pdm::PROPERTIES,
    crate::pdm::RELEASES,
    crate::board::BOARDS,
    crate::board::preset::PRESETS,
    crate::import::record::IMPORTS,
    crate::sim::bench::SIMS,
    crate::dreview::record::REVIEW,
    crate::comment::COMMENTS,
    crate::rulelang::rule::DIR,
];

impl ryu_git::Layout for crate::Eda {
    const NAME: &'static str = "ryueda";
    const MANIFEST: &'static str = MANIFEST;
    const ROOT_FILES: &'static [&'static str] = &ROOT_FILES;
    const FOLDERS: &'static [&'static str] = &FOLDERS;
    fn project_file(rel: &str) -> bool {
        project_file(rel)
    }
}

/// A ryueda project's repository.
pub type Repo = ryu_git::Repo<crate::Eda>;

/// Whether `rel` is a file a session tracks
/// ([`crate::project::Project::tracked`]): the root files, a file of
/// `designs/`, `rails/` or `classes/`, a block's files and its parts'
/// (`blocks/<b>/<f>`, `blocks/<b>/<dir>/<f>`), and the library's
/// (`library/<f>`, `library/<dir>/<f>`), and PDM's (`properties/<f>`,
/// `releases/<part>/<f>`; `ryupdm.json` is a root file), and boards'
/// (`boards/<b>/board.json`, `rules.json` and `lint.json`,
/// `boards/<b>/placements/<o>.json`,
/// `tracks/<id>.json`, `vias/<id>.json`, `holes/<id>.json`, and the
/// other object folders, `documents/<id>.json` among them).
pub fn project_file(rel: &str) -> bool {
    if ROOT_FILES.contains(&rel) {
        return true;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    match parts.as_slice() {
        [d, _] => [
            crate::conn::DESIGNS,
            crate::conn::RAILS,
            crate::conn::CLASSES,
            library::DIR,
            crate::pdm::PROPERTIES,
            crate::board::preset::PRESETS,
            crate::import::record::IMPORTS,
            crate::sim::bench::SIMS,
            crate::dreview::record::REVIEW,
            crate::comment::COMMENTS,
            crate::rulelang::rule::DIR,
        ]
        .contains(d),
        [d, c, _] if *d == crate::dreview::record::REVIEW => {
            *c == crate::dreview::checklist::CHECKLISTS_DIR
        }
        [d, _, f] if *d == crate::board::BOARDS => {
            *f == crate::board::BOARD_FILE
                || *f == crate::board::RULES_FILE
                || *f == crate::board::lint::FILE
        }
        [d, _, p, _] if *d == crate::board::BOARDS => [
            crate::board::PLACEMENTS,
            crate::board::TRACKS,
            crate::board::VIAS,
            crate::board::HOLES,
            crate::board::file::KEEPOUTS,
            crate::board::file::ROOMS,
            crate::board::file::DRAWINGS,
            crate::board::file::POURS,
            crate::si::channel::CHANNELS,
            crate::board::document::DOCUMENTS,
        ]
        .contains(p),
        [d, _, _] => *d == crate::conn::BLOCKS || *d == library::DIR || *d == crate::pdm::RELEASES,
        [d, _, _, _] => *d == crate::conn::BLOCKS,
        _ => false,
    }
}

/// The project as a revision has it.
#[derive(Debug)]
pub struct Revision {
    /// The commit, in hex.
    pub commit: String,
    /// The project folder's tree and each alias's folder's: equal keys,
    /// equal files.
    pub key: String,
    /// The project's files and each usable alias's (`../lib/…`), by path
    /// relative to the project, as a session holds them.
    pub files: Files,
    /// Each alias's folder (as the manifest writes it), or why it can't
    /// be used at this revision.
    pub aliases: BTreeMap<Id, Result<String>>,
}

fn missing(why: String) -> Error {
    Error::new(Code::LibraryMissing, why)
}

/// `path` (relative to the project at `prefix`, as a manifest writes it)
/// relative to the work tree's root; `None` when it leads out of it.
fn in_repository(prefix: &str, path: &str) -> Option<String> {
    let mut at: Vec<&str> = prefix.split('/').filter(|s| !s.is_empty()).collect();
    for s in path.split('/') {
        if s == ".." {
            at.pop()?;
        } else if !s.is_empty() {
            at.push(s);
        }
    }
    Some(at.join("/"))
}

/// An alias's library project at `commit`: its folder's tree and its
/// files (manifest, attributes, style, `library/` two levels deep), or why
/// it can't be used there, as [`crate::project::resolve`] judges it on disk.
fn alias_at(
    repo: &Repo,
    commit: &str,
    path: &str,
    rev: &str,
) -> Result<(String, BTreeMap<String, Vec<u8>>)> {
    if !path_ok(path) {
        return Err(missing(format!(
            "library path {path:?} isn't a relative path of folder names joined by /"
        )));
    }
    let Some(folder) = in_repository(repo.prefix(), path) else {
        return Err(missing(format!("{path} leads out of the repository")));
    };
    if folder == repo.prefix().trim_end_matches('/') {
        return Err(missing(format!(
            "{path} is this project, not a library project beside it"
        )));
    }
    let Some(tree) = repo.tree_at(commit, &folder)? else {
        return Err(missing(format!("no folder at {path} at {rev}")));
    };
    let bytes = repo
        .file_at(commit, &join(&folder, MANIFEST))?
        .ok_or_else(|| {
            missing(format!(
                "{path} holds no ryueda project ({MANIFEST}) at {rev}"
            ))
        })?;
    let m = Manifest::read(&bytes)
        .map_err(|e| missing(format!("{path}/{MANIFEST} at {rev}: {}", e.message)))?;
    if m.project_kind != ProjectKind::Library {
        return Err(missing(format!(
            "{path} is a design project at {rev}, not a library project"
        )));
    }
    if !m.libraries.is_empty() {
        return Err(Error::new(
            Code::LibraryNested,
            format!("{path} names libraries of its own at {rev}; a library project can't"),
        ));
    }
    let files = library_at(repo, commit, &folder)?
        .into_iter()
        .map(|(p, id)| Ok((p, repo.blob(id)?)))
        .collect::<Result<_>>()?;
    Ok((tree, files))
}

/// What a session loads of the library project in `folder` (relative to
/// the work tree's root), as `commit` has it: its manifest, attributes and
/// style, and `library/` two levels deep; the objects, unread.
fn library_at(
    repo: &Repo,
    commit: &str,
    folder: &str,
) -> Result<BTreeMap<String, ryu_git::ObjectId>> {
    let mut out = BTreeMap::new();
    for f in [MANIFEST, crate::project::ATTRIBUTES, STYLE] {
        if let Some(id) = repo.file_id_at(commit, &join(folder, f))? {
            out.insert(f.to_owned(), id);
        }
    }
    for (p, id) in repo.file_ids_at(commit, &join(folder, library::DIR))? {
        if p.matches('/').count() <= 1 {
            out.insert(join(library::DIR, &p), id);
        }
    }
    Ok(out)
}

/// The folder (relative to the work tree's root) of the library at `path`,
/// where this repository's commits can speak for it: not one outside the
/// repository, in a repository or a submodule of its own, or reached by a
/// symlink. A folder that is gone is judged by the nearest above it.
fn ours(root: &Path, repo: &Repo, path: &str) -> Option<String> {
    let folder = in_repository(repo.prefix(), path).filter(|_| path_ok(path))?;
    if folder == repo.prefix().trim_end_matches('/') {
        return None;
    }
    let mut at = path;
    while crate::session::path_of(root, at)
        .symlink_metadata()
        .is_err()
    {
        if at.is_empty() {
            return None;
        }
        at = at.rsplit_once('/').map_or("", |(up, _)| up);
    }
    let there = Repo::open(&crate::session::path_of(root, at)).ok()??;
    let top = |r: &Repo| r.gix().workdir().and_then(|d| d.canonicalize().ok());
    let same = top(&there)? == top(repo)?
        && there.prefix().trim_end_matches('/') == in_repository(repo.prefix(), at)?;
    same.then_some(folder)
}

/// What a comparison was of.
#[derive(Clone)]
struct Of {
    head: Option<String>,
    /// The session's files: not kept alive, nor their next write made to
    /// copy them.
    files: std::sync::Weak<Files>,
    /// Each library's folder, as [`ours`] has it.
    folders: Vec<Option<String>>,
}

/// A comparison of a session's files with a commit, and what the next one
/// needn't look at again.
#[derive(Clone, Default)]
struct Compared {
    /// The large files that were as committed.
    same: ryu_git::Same,
    /// Files of libraries the session can't use that were as committed, by
    /// path: their length and time on the disk, and the object.
    disk: BTreeMap<String, (u64, std::time::SystemTime, ryu_git::ObjectId)>,
    /// What it was of. `None` where it read the disk, which tells nobody
    /// when it changes, or found more than is worth keeping.
    of: Option<Of>,
    changes: Vec<Value>,
}

/// How long a file must have been as it is for its length and time to
/// say that it still is: longer than any file system's clock ticks.
const SETTLED: std::time::Duration = std::time::Duration::from_secs(3);

impl Compared {
    /// The most changes kept for the next request.
    const ROWS: usize = 1_000;
}

/// What `files` (the session's) hold that differs from the commit `head`:
/// the project's own, and its libraries' (#2919). The files of a library
/// this repository doesn't hold ([`ours`]) are in no commit of it, so all
/// of them are listed. `last` is the comparison made before this one.
fn changes(
    root: &Path,
    repo: &Repo,
    head: Option<&str>,
    files: &Arc<Files>,
    last: Compared,
) -> Result<Compared> {
    let manifest = files.get(MANIFEST).and_then(|b| Manifest::read(b).ok());
    let libraries: Vec<String> = (manifest.into_iter())
        .flat_map(|m| m.libraries.into_values())
        .filter(|a| a.url.is_none())
        .map(|a| a.path)
        .collect();
    let folders: Vec<Option<String>> = (libraries.iter())
        .map(|p| head.and_then(|_| ours(root, repo, p)))
        .collect();
    if let Some(of) = &last.of
        && of.head.as_deref() == head
        && std::ptr::eq(of.files.as_ptr(), Arc::as_ptr(files))
        && of.folders == folders
    {
        return Ok(last);
    }
    let Compared {
        mut same,
        disk: known,
        ..
    } = last;
    // `files` and what was read of libraries the session can't use.
    let (mut all, mut unusable) = (std::borrow::Cow::Borrowed(&**files), false);
    let (mut beside, mut disk) = (BTreeMap::new(), BTreeMap::new());
    for (path, folder) in libraries.iter().zip(&folders) {
        let (Some(h), Some(folder)) = (head, folder) else {
            continue;
        };
        // A session holds nothing of a library it can't use, such as one
        // deleted: what the commit has of it is looked for on the disk.
        let held = files.contains_key(&join(path, MANIFEST));
        unusable |= !held;
        for (p, id) in library_at(repo, h, folder)? {
            let p = join(path, &p);
            if !held {
                let at = crate::session::path_of(root, &p);
                let now = std::fs::metadata(&at)
                    .and_then(|m| Ok((m.len(), m.modified()?, id)))
                    .ok();
                if let Some(now) = now {
                    if known.get(&p) == Some(&now) {
                        disk.insert(p, now);
                        continue;
                    }
                    if let Ok(b) = std::fs::read(&at) {
                        all.to_mut().insert(p.clone(), b.into());
                        // One written just now could be again with the
                        // same length and time, as Git reckons too.
                        if now.1.elapsed().is_ok_and(|d| d >= SETTLED) {
                            disk.insert(p.clone(), now);
                        }
                    }
                }
            }
            beside.insert(p, id);
        }
    }
    let changes = repo.changed_with(head, &all, beside, &mut same)?;
    for c in &changes {
        disk.remove(c["path"].as_str().unwrap_or_default());
    }
    let keep = !unusable && changes.len() <= Compared::ROWS;
    Ok(Compared {
        same,
        disk,
        of: keep.then(|| Of {
            head: head.map(str::to_owned),
            files: Arc::downgrade(files),
            folders,
        }),
        changes,
    })
}

/// The commit `rev` names and the key of what the project reads there,
/// reading only trees and the manifest: what a session's cache is keyed
/// by.
pub fn key(root: &Path, rev: &str) -> Result<(String, String)> {
    let repo: Repo = ryu_git::repo::repo(root)?;
    let (commit, tree) = repo.locate(rev)?;
    let mut key = tree;
    let manifest = repo.file_at(
        &commit,
        &join(repo.prefix().trim_end_matches('/'), MANIFEST),
    )?;
    if let Some(m) = manifest.and_then(|b| Manifest::read(&b).ok()) {
        for (alias, a) in &m.libraries {
            let t = in_repository(repo.prefix(), &a.path)
                .map(|f| repo.tree_at(&commit, &f))
                .transpose()?
                .flatten()
                .unwrap_or_default();
            key.push_str(&format!(";{alias}={t}"));
        }
    }
    Ok((commit, key))
}

/// The project at `root` as `rev` has it, with its aliases: what
/// [`crate::project::Project::load_from`] takes. `not_a_git_repo` outside
/// a repository, `rev_not_found` for a revision it doesn't have; an alias
/// that can't be used there fails only what names it, as on disk.
pub fn revision(root: &Path, rev: &str) -> Result<Revision> {
    let repo: Repo = ryu_git::repo::repo(root)?;
    let r = repo.revision(rev)?;
    let (_, key) = key(root, &r.commit)?;
    let mut files: Files = r
        .files
        .into_iter()
        .filter(|(p, _)| project_file(p))
        .collect();
    let mut aliases = BTreeMap::new();
    let manifest = files.get(MANIFEST).and_then(|b| Manifest::read(b).ok());
    for (alias, a) in manifest.map(|m| m.libraries).unwrap_or_default() {
        let found = alias_at(&repo, &r.commit, &a.path, rev)
            .map_err(|e| e.with("alias", &alias).with("path", &a.path));
        let base = found.map(|(_, lib)| {
            for (p, b) in lib {
                files.insert(join(&a.path, &p), b.into());
            }
            a.path.clone()
        });
        aliases.insert(alias, base);
    }
    Ok(Revision {
        commit: r.commit,
        key,
        files,
        aliases,
    })
}

/// The date of the last commit that touched the project at `root`, as
/// an ISO date in UTC; empty outside Git, before the first commit, or
/// when `files` (the session's) differ from `HEAD` (plan 18.A). Its walk
/// back to that commit is [`history`]'s, made ahead and kept as its is
/// (#2631).
pub(crate) fn commit_date(root: &Path, files: &Arc<Files>, held: &mut Histories) -> String {
    let mut date = || -> Result<Option<i64>> {
        let made = held.made.take();
        let repo: Repo = ryu_git::repo::repo(root)?;
        let head = repo.head_commit();
        let mut made = made.filter(|m| m.head == head);
        let Some(h) = &head else {
            return Ok(None);
        };
        if !held
            .uncommitted(root, &repo, Some(h), files, &mut made)?
            .is_empty()
        {
            return Ok(None);
        }
        let walk = held.walk(&repo, h, 1, made.as_ref())?;
        Ok(walk.commits.first().and_then(|c| c["time"].as_i64()))
    };
    (date().ok().flatten())
        .map(|t| crate::title_block::civil(t.div_euclid(86_400)))
        .unwrap_or_default()
}

/// The date of `commit` (`YYYY-MM-DD`, UTC), for `{commit_date}` at a
/// revision; empty when it can't be read.
pub fn commit_date_at(root: &Path, commit: &str) -> String {
    let Ok(repo) = ryu_git::repo::repo(root) else {
        return String::new();
    };
    let repo: Repo = repo;
    repo.commit_time(commit)
        .map(|t| crate::title_block::civil(t.div_euclid(86_400)))
        .unwrap_or_default()
}

/// How many commits `history.log` gives unless told.
pub(crate) const HISTORY: usize = 50;

/// The commits a walk of the history from `head` found that changed the
/// project: at most `limit` of them. For a small project in a large
/// repository it walks the whole history (#2631).
#[derive(Debug)]
pub(crate) struct Walk {
    head: String,
    limit: usize,
    commits: Vec<Value>,
    /// Whether another walk from `head` would find the same: not in a
    /// shallow clone, whose history can grow under commits it has.
    lasting: bool,
}

impl Walk {
    /// The most commits, and files they changed, a kept walk has.
    const ROWS: usize = 20_000;

    /// Walks the history. `walked` is called once it has.
    fn make(repo: &Repo, head: &str, limit: usize, walked: impl FnOnce()) -> Result<Walk> {
        // Asked before the walk and after it: a clone completed meanwhile
        // was walked as far as it went before (as #2613).
        let whole = !repo.is_shallow();
        let commits = repo.log_from(head, None, limit)?;
        walked();
        Ok(Walk {
            head: head.to_owned(),
            limit,
            commits,
            lasting: whole && !repo.is_shallow(),
        })
    }

    /// The first `limit` commits from `head`, if this walk is from it and
    /// went far enough.
    fn answer(&self, head: &str, limit: usize) -> Option<&[Value]> {
        let far = limit <= self.limit || self.commits.len() < self.limit;
        (self.head == head && far).then(|| &self.commits[..limit.min(self.commits.len())])
    }

    fn keeps(&self) -> bool {
        let files = |c: &Value| c["files"].as_array().map_or(0, Vec::len);
        self.lasting && self.commits.iter().map(|c| 1 + files(c)).sum::<usize>() <= Self::ROWS
    }
}

#[cfg(test)]
thread_local! {
    /// Called by this thread's next walk made ahead of the lock.
    static WALKING: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

fn walked_ahead() {
    #[cfg(test)]
    if let Some(f) = WALKING.take() {
        f();
    }
}

/// What `history.log` answers, worked out before it takes the daemon's
/// lock (#2618, #2631), and what it was worked out from: under the lock
/// each part is used only if that still holds ([`history`]).
pub(crate) struct Ahead {
    head: Option<String>,
    files: Arc<Files>,
    walk: Option<Arc<Walk>>,
    compared: Compared,
}

/// What the last request found, for the next ([`Histories::known`]).
#[derive(Default)]
pub(crate) struct Known {
    walk: Option<Arc<Walk>>,
    last: Compared,
}

/// What a session holds for `history.log`.
#[derive(Default)]
pub(crate) struct Histories {
    /// The last walk, for the next request from the same head.
    kept: Option<Arc<Walk>>,
    /// The last comparison, for the next.
    last: Compared,
    /// What was made for the request about to be answered, which takes it.
    made: Option<Ahead>,
    /// How often [`history`] compared the files with `HEAD` itself, the
    /// lock held.
    #[cfg(test)]
    pub(crate) compared: usize,
    /// How often it walked the history itself.
    #[cfg(test)]
    pub(crate) walked: usize,
}

impl Histories {
    /// The walk and the comparison to look in before making others without
    /// the lock. What was made for a request that never took it is let go
    /// of.
    pub(crate) fn known(&mut self) -> Known {
        self.made = None;
        Known {
            walk: self.kept.clone(),
            last: self.last.clone(),
        }
    }

    /// Takes in what was made for the request about to be answered.
    pub(crate) fn put(&mut self, made: Ahead) {
        self.made = Some(made);
    }

    /// A walk from `head` of `limit` commits: the one made, else the one
    /// kept, else walked now, the lock held; and kept for the next.
    fn walk(
        &mut self,
        repo: &Repo,
        head: &str,
        limit: usize,
        made: Option<&Ahead>,
    ) -> Result<Arc<Walk>> {
        let known = (made.and_then(|m| m.walk.as_ref()).into_iter())
            .chain(&self.kept)
            .find(|w| w.answer(head, limit).is_some())
            .cloned();
        let walk = match known {
            Some(w) => w,
            None => {
                #[cfg(test)]
                {
                    self.walked += 1;
                }
                Arc::new(Walk::make(repo, head, limit, || {})?)
            }
        };
        self.kept = walk.keeps().then(|| walk.clone());
        Ok(walk)
    }

    /// What `files` hold that differs from `head`: what was made, where it
    /// is of these very files, else compared now, the lock held.
    fn uncommitted(
        &mut self,
        root: &Path,
        repo: &Repo,
        head: Option<&str>,
        files: &Arc<Files>,
        made: &mut Option<Ahead>,
    ) -> Result<Vec<Value>> {
        self.last = match made {
            Some(m) if Arc::ptr_eq(&m.files, files) => std::mem::take(&mut m.compared),
            _ => {
                #[cfg(test)]
                {
                    self.compared += 1;
                }
                changes(root, repo, head, files, std::mem::take(&mut self.last))?
            }
        };
        // Not kept for the next: handed over, not copied.
        Ok(match self.last.of {
            Some(_) => self.last.changes.clone(),
            None => std::mem::take(&mut self.last.changes),
        })
    }
}

/// `history.log`'s work, or `{commit_date}`'s (no `limit`), made before
/// the daemon's lock is taken. Whatever goes wrong here, [`history`] meets
/// again and says.
pub(crate) fn ahead(
    root: &Path,
    files: Arc<Files>,
    known: Known,
    limit: Option<usize>,
) -> Option<Ahead> {
    let (limit, date) = (limit.unwrap_or(1), limit.is_none());
    let repo: Repo = ryu_git::repo::repo(root).ok()?;
    let Known { mut walk, mut last } = known;
    // Again where someone committed meanwhile, which `history` would
    // otherwise do with the lock held.
    for _ in 0..3 {
        let head = repo.head_commit();
        last = changes(root, &repo, head.as_deref(), &files, last).ok()?;
        walk = match &head {
            // Changed files have no commit's date, so nothing is walked.
            _ if date && !last.changes.is_empty() => walk,
            Some(h) => match walk.filter(|w| w.answer(h, limit).is_some()) {
                Some(w) => Some(w),
                None => Some(Arc::new(Walk::make(&repo, h, limit, walked_ahead).ok()?)),
            },
            None => None,
        };
        if repo.head_commit() == head {
            return Some(Ahead {
                head,
                files,
                walk,
                compared: last,
            });
        }
    }
    None
}

/// `history.log` (plan 13.A): up to `limit` commits that changed the
/// project at `root`, newest first (`id`, `author`, `time`, `subject`,
/// `files`), and `uncommitted`, what `files` (the session's) holds that
/// differs from `HEAD`. `not_a_git_repo` outside a repository.
///
/// What [`ahead`] made is used only where it is what would be made now:
/// the walk while `HEAD` is the commit it is from, the comparison while
/// `files` are the very files compared too. So an answer is never from
/// before a write already answered.
pub(crate) fn history(
    root: &Path,
    files: &Arc<Files>,
    held: &mut Histories,
    limit: usize,
) -> Result<Value> {
    let made = held.made.take();
    let repo: Repo = ryu_git::repo::repo(root)?;
    let head = repo.head_commit();
    let mut made = made.filter(|m| m.head == head);
    let mut commits = Vec::new();
    if let Some(h) = &head {
        let walk = held.walk(&repo, h, limit, made.as_ref())?;
        commits.extend_from_slice(&walk.commits[..limit.min(walk.commits.len())]);
    }
    let uncommitted = held.uncommitted(root, &repo, head.as_deref(), files, &mut made)?;
    Ok(json!({"commits": commits, "uncommitted": uncommitted}))
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn route_files_are_project_files() {
        for f in [
            "boards/b/tracks/t1.json",
            "boards/b/vias/v1.json",
            "boards/b/holes/h1.json",
            "boards/b/placements/r1.json",
            "boards/b/rules.json",
            "presets/acme-2l.json",
            "imports/kicad.json",
            "sims/i2c.json",
            "review/r1.json",
            "review/checklists/power.json",
            "comments/c1.json",
        ] {
            assert!(super::project_file(f), "{f}");
        }
        assert!(!super::project_file("review/notes/x.json"));
        assert!(!super::project_file("boards/b/notes/x.json"));
    }

    use super::*;
    use crate::project::tests::{library_in, manifest};
    use crate::project::{Project, ProjectKind};
    use crate::session::Session;

    /// `git`, reading no user's or system's config, with a fixed identity
    /// and dates.
    pub(crate) fn git_command() -> std::process::Command {
        let mut git = std::process::Command::new("git");
        git.env(
            "GIT_CONFIG_GLOBAL",
            std::env::temp_dir().join("ryueda-no-gitconfig"),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
        ]);
        git
    }

    /// Runs git in `dir`; panics on failure.
    pub(crate) fn git(dir: &Path, args: &[&str]) {
        let out = git_command().args(args).current_dir(dir).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn the_project_and_its_library_at_a_revision() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        git(top, &["init", "-q"]);
        let (board, lib) = (top.join("board"), top.join("lib"));
        manifest(&lib, ProjectKind::Library, &[]);
        library_in(&lib);
        manifest(&board, ProjectKind::Design, &[("passives", "../lib")]);
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "one"]);
        let first = Project::load(&board).unwrap();
        // The library changes on disk and in a second commit.
        std::fs::remove_file(lib.join("library/symbols/r.json")).unwrap();
        git(top, &["commit", "-q", "-am", "two"]);
        let r = revision(&board, "HEAD~1").unwrap();
        assert_eq!(r.commit.len(), 40);
        assert!(r.files.contains_key("../lib/library/symbols/r.json"));
        assert!(r.files.contains_key("ryueda.json"));
        let p = Project::load_from(&board, &r.files, &r.aliases, &crate::pin::NoPins).unwrap();
        assert_eq!(p.revision, first.revision);
        assert_eq!(
            p.library("passives").unwrap().revision,
            first.library("passives").unwrap().revision
        );
        // Equal trees, equal keys; a changed library, another key.
        assert_eq!(key(&board, "HEAD~1").unwrap().1, r.key);
        assert_ne!(key(&board, "HEAD").unwrap().1, r.key);
        assert!(matches!(revision(&board, "nope"), Err(e) if e.code == Code::RevNotFound));
    }

    /// A project committed once in a repository of its own, its session
    /// in a daemon's slot.
    fn committed() -> (tempfile::TempDir, Option<Session>) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        manifest(root, ProjectKind::Design, &[]);
        git(root, &["init", "-q"]);
        git(root, &["add", "."]);
        git(root, &["commit", "-q", "-m", "one"]);
        let s = Session::open(root).unwrap();
        (dir, Some(s))
    }

    fn call(slot: &mut Option<Session>, method: &str, params: Value) -> Value {
        let c = crate::proto::Call::from_rpc(method, Some(params)).unwrap();
        crate::server::answer(slot.as_mut().unwrap(), None, None, c, &Default::default())
            .unwrap()
            .result
    }

    /// `history.log`'s work made as the daemon makes it, without the lock,
    /// then `meanwhile`, then its answer.
    fn log_with(
        slot: &mut Option<Session>,
        limit: usize,
        meanwhile: impl FnOnce(&mut Option<Session>),
    ) -> Value {
        let ask = crate::proto::Request::HistoryLog { limit: Some(limit) };
        let work = crate::server::prepare(slot, &ask, &Default::default()).unwrap();
        let put = work();
        meanwhile(slot);
        put(slot.as_mut().unwrap());
        call(slot, "history.log", json!({"limit": limit}))
    }

    fn subjects(v: &Value) -> Vec<&str> {
        let commits = v["commits"].as_array().unwrap().iter();
        commits.map(|c| c["subject"].as_str().unwrap()).collect()
    }

    /// (how often it compared, how often it walked) with the lock held.
    fn under_the_lock(slot: &Option<Session>) -> (usize, usize) {
        let h = &slot.as_ref().unwrap().histories;
        (h.compared, h.walked)
    }

    /// #2618: `history.log`'s work is made without the daemon's lock, but
    /// its answer is never from before a write already answered, a file
    /// changed outside the session or a commit.
    #[test]
    fn a_history_is_never_older_than_a_write_already_answered() {
        let (dir, mut slot) = committed();
        let quiet = log_with(&mut slot, 50, |_| {});
        assert_eq!(subjects(&quiet), ["one"]);
        assert_eq!(quiet["uncommitted"], json!([]));
        assert_eq!(under_the_lock(&slot), (0, 0), "worked out under the lock");

        // Another client's write is answered between the work and the
        // answer.
        let v = log_with(&mut slot, 50, |s| {
            call(s, "rail.add", json!({"name": "VCC", "id": "vcc"}));
        });
        let rail = json!([{"path": "rails/vcc.json", "change": "created"}]);
        assert_eq!(v["uncommitted"], rail);
        assert_eq!(under_the_lock(&slot), (1, 0));
        assert_eq!(log_with(&mut slot, 50, |_| {}), v);
        assert_eq!(under_the_lock(&slot), (1, 0));

        // A file changed behind the session's back.
        let v = log_with(&mut slot, 50, |_| {
            std::fs::remove_file(dir.path().join("rails/vcc.json")).unwrap();
        });
        assert_eq!(v, quiet);

        // A commit, the files the same.
        call(&mut slot, "rail.add", json!({"name": "VCC", "id": "vcc"}));
        let v = log_with(&mut slot, 50, |_| {
            git(dir.path(), &["add", "."]);
            git(dir.path(), &["commit", "-q", "-m", "two"]);
        });
        assert_eq!(subjects(&v), ["two", "one"]);
        assert_eq!(v["uncommitted"], json!([]));
    }

    /// The last walk is kept for its head and answers what a fresh one
    /// would at any limit; a shallow clone's isn't kept, not even where
    /// the clone was completed during the walk.
    #[test]
    fn a_kept_walk_answers_what_a_fresh_one_would() {
        let (dir, mut slot) = committed();
        for n in 0..3 {
            let rail = json!({"name": format!("V{n}"), "id": format!("v{n}")});
            call(&mut slot, "rail.add", rail);
            git(dir.path(), &["add", "."]);
            git(dir.path(), &["commit", "-q", "-m", &format!("c{n}")]);
        }
        let repo: Repo = ryu_git::repo::repo(dir.path()).unwrap();
        for limit in [2, 1, 3, 0, 4, 9, 50, 2] {
            let want = json!(repo.log(None, limit).unwrap());
            assert_eq!(
                log_with(&mut slot, limit, |_| {})["commits"],
                want,
                "{limit}"
            );
        }
        assert_eq!(under_the_lock(&slot).1, 0);
        // Another write moves no head: nothing is walked again.
        let held = slot.as_mut().unwrap().histories.known().walk.unwrap();
        log_with(&mut slot, 50, |s| {
            call(s, "rail.add", json!({"name": "VCC", "id": "vcc"}));
        });
        let now = slot.as_mut().unwrap().histories.known().walk.unwrap();
        assert!(Arc::ptr_eq(&held, &now), "walked again");

        let to = tempfile::tempdir().unwrap();
        let from = format!("file://{}", dir.path().display());
        git(to.path(), &["clone", "-q", "--depth", "1", &from, "c"]);
        let clone = to.path().join("c");
        let repo: Repo = ryu_git::repo::repo(&clone).unwrap();
        let head = repo.head_commit().unwrap();
        assert!(!Walk::make(&repo, &head, 50, || {}).unwrap().keeps());
        let whole = || git(&clone, &["fetch", "-q", "--unshallow"]);
        assert!(!Walk::make(&repo, &head, 50, whole).unwrap().keeps());
        assert!(Walk::make(&repo, &head, 50, || {}).unwrap().keeps());
    }

    /// #2631: `{commit_date}`'s walk is made without the daemon's lock and
    /// kept, where a title block reads it alone; and the date is none as
    /// soon as a write is answered.
    #[test]
    fn a_commit_date_is_walked_for_before_the_lock() {
        let (dir, mut slot) = committed();
        let ask = |slot: &mut Option<Session>| {
            let c = crate::proto::Call::from_rpc("output", Some(json!({}))).unwrap();
            crate::server::prepare(slot, &c.req, &Default::default())
        };
        assert!(ask(&mut slot).is_none(), "nothing reads the date");
        let block = json!({"name": "Dated", "variants": {"first": {
            "size": [100_000_000, 20_000_000],
            "cells": [{"rect": [0, 0, 50_000_000, 20_000_000],
                "text": "C {commit_date}", "size": 3_500_000}]}}});
        let put = json!({"id": "dated", "template": block});
        call(&mut slot, "title_block.put", put);
        call(
            &mut slot,
            "style.title_block.set",
            json!({"set": [["template", "dated"]]}),
        );
        // The date as an answer reads it, its work made ahead.
        let date = |slot: &mut Option<Session>, meanwhile: &dyn Fn(&mut Session)| {
            let made = ask(slot).expect("the date is read")();
            let s = slot.as_mut().unwrap();
            meanwhile(s);
            made(s);
            let (root, files) = (s.root().to_path_buf(), s.files());
            commit_date(&root, &files, &mut s.histories)
        };
        assert_eq!(date(&mut slot, &|_| {}), "", "not committed yet");
        assert!(slot.as_ref().unwrap().histories.kept.is_none(), "walked");
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "two"]);
        assert_eq!(date(&mut slot, &|_| {}), "2026-01-01");
        assert_eq!(under_the_lock(&slot), (0, 0), "worked out under the lock");
        // While another thread is in that walk, held here until it may end,
        // the session answers another request.
        slot.as_mut().unwrap().histories.kept = None;
        let work = ask(&mut slot).expect("the date is read");
        let (begun, has_begun) = std::sync::mpsc::channel();
        let (go, may_end) = std::sync::mpsc::channel::<()>();
        let walking = std::thread::spawn(move || {
            WALKING.set(Some(Box::new(move || {
                begun.send(()).unwrap();
                may_end.recv().unwrap();
            })));
            work()
        });
        has_begun.recv().expect("the work walks");
        let rails = call(&mut slot, "rail.list", json!({}));
        assert!(rails.is_object() || rails.is_array(), "{rails}");
        assert!(!walking.is_finished(), "answered while it walked");
        go.send(()).unwrap();
        let made = walking.join().unwrap();
        made(slot.as_mut().unwrap());
        assert_eq!(date(&mut slot, &|_| {}), "2026-01-01");
        assert_eq!(under_the_lock(&slot), (0, 0), "worked out under the lock");
        // `history.log`'s longer walk serves it, and stays the one kept.
        log_with(&mut slot, 50, |_| {});
        assert_eq!(date(&mut slot, &|_| {}), "2026-01-01");
        let kept = &slot.as_ref().unwrap().histories.kept;
        assert_eq!(kept.as_ref().unwrap().limit, 50);
        // Another client's write, answered between the work and the date.
        let write = |s: &mut Session| {
            let rail = json!({"name": "VCC", "id": "vcc"});
            let c = crate::proto::Call::from_rpc("rail.add", Some(rail)).unwrap();
            crate::server::answer(s, None, None, c, &Default::default()).unwrap();
        };
        assert_eq!(date(&mut slot, &write), "");
        assert_eq!(under_the_lock(&slot), (1, 0));
    }

    #[test]
    fn an_alias_out_of_the_repository_is_missing_at_the_revision() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().join("repo");
        std::fs::create_dir_all(&top).unwrap();
        git(&top, &["init", "-q"]);
        let board = top.join("board");
        manifest(
            &board,
            ProjectKind::Design,
            &[("far", "../../far"), ("gone", "../gone")],
        );
        git(&top, &["add", "."]);
        git(&top, &["commit", "-q", "-m", "one"]);
        let r = revision(&board, "HEAD").unwrap();
        let far = r.aliases[&Id::parse("far", "t").unwrap()]
            .as_ref()
            .unwrap_err();
        assert_eq!(far.code, Code::LibraryMissing);
        assert!(
            far.message.contains("out of the repository"),
            "{}",
            far.message
        );
        let gone = r.aliases[&Id::parse("gone", "t").unwrap()]
            .as_ref()
            .unwrap_err();
        assert!(gone.message.contains("at HEAD"), "{}", gone.message);
    }

    /// A repository of `board` with the aliases `at`, and of `lib`; its
    /// first commit holds them.
    fn board_and_library(at: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        git(top, &["init", "-q"]);
        manifest(&top.join("lib"), ProjectKind::Library, &[]);
        library_in(&top.join("lib"));
        manifest(&top.join("board"), ProjectKind::Design, at);
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "one"]);
        dir
    }

    /// `history.log`'s `uncommitted` as `change path`, and `{commit_date}`,
    /// each made ahead of the lock and under it alike.
    fn changed(board: &Path) -> (Vec<String>, String) {
        let mut slot = Some(Session::open(board).unwrap());
        let ahead = log_with(&mut slot, 50, |_| {});
        assert_eq!(under_the_lock(&slot), (0, 0));
        assert_eq!(call(&mut slot, "history.log", json!({"limit": 50})), ahead);
        assert_eq!(under_the_lock(&slot).0, 1);
        let text = |v: &Value, k: &str| v[k].as_str().unwrap().to_owned();
        let changes = ahead["uncommitted"].as_array().unwrap().iter();
        let s = slot.as_mut().unwrap();
        let files = s.files();
        (
            changes
                .map(|c| format!("{} {}", text(c, "change"), text(c, "path")))
                .collect(),
            commit_date(board, &files, &mut s.histories),
        )
    }

    /// #2919: a library committed beside the project, or inside it, is
    /// uncommitted only where it differs from the commit.
    #[test]
    fn a_library_is_uncommitted_only_where_it_differs_from_head() {
        let dir = board_and_library(&[("parts", "../lib"), ("own", "vendor/lib")]);
        let (top, board) = (dir.path(), dir.path().join("board"));
        let own = board.join("vendor/lib");
        manifest(&own, ProjectKind::Library, &[]);
        library_in(&own);
        let (v, date) = changed(&board);
        assert!(
            v.iter().all(|c| c.starts_with("created vendor/lib/")) && v.len() > 2,
            "{v:?}"
        );
        assert_eq!(date, "");
        // What a session doesn't load of a library isn't its business.
        std::fs::write(top.join("lib/notes.txt"), "n").unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "two"]);
        std::fs::write(top.join("lib/notes.txt"), "other").unwrap();
        assert_eq!(changed(&board), (vec![], "2026-01-01".to_owned()));

        let lib = top.join("lib");
        let symbol = lib.join("library/symbols/r.json");
        let was = std::fs::read(&symbol).unwrap();
        std::fs::write(lib.join("library/symbols/new.json"), &was).unwrap();
        std::fs::write(own.join(".gitattributes"), "*.step binary\n").unwrap();
        let mut more = was.clone();
        more.push(b'\n');
        std::fs::write(&symbol, more).unwrap();
        let gone = lib.join("library/footprints/r_0402_1005metric.json");
        std::fs::remove_file(&gone).unwrap();
        assert_eq!(
            changed(&board),
            (
                vec![
                    "deleted ../lib/library/footprints/r_0402_1005metric.json".to_owned(),
                    "created ../lib/library/symbols/new.json".to_owned(),
                    "modified ../lib/library/symbols/r.json".to_owned(),
                    "created vendor/lib/.gitattributes".to_owned(),
                ],
                String::new()
            )
        );
    }

    /// What is unchanged isn't compared again: not with the same files and
    /// commit, and after a write or a commit not a large file neither
    /// touched, whose object in the repository isn't even read. A library's
    /// folder that is another repository's meanwhile is noticed though its
    /// files are the same.
    #[test]
    fn a_large_library_file_is_compared_once() {
        let dir = board_and_library(&[("parts", "../lib")]);
        let (top, board) = (dir.path(), dir.path().join("board"));
        let big = top.join("lib/library/spice/big.lib");
        std::fs::create_dir_all(big.parent().unwrap()).unwrap();
        std::fs::write(&big, "* a comment\n".repeat(5_000)).unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "two"]);
        // Compared by its id alone: its object can be gone.
        let id = git_command()
            .args(["rev-parse", "HEAD:lib/library/spice/big.lib"])
            .current_dir(top)
            .output()
            .unwrap();
        let id = String::from_utf8(id.stdout).unwrap();
        let (a, b) = id.trim().split_at(2);
        let object = top.join(".git/objects").join(a).join(b);
        std::fs::rename(&object, top.join("object")).unwrap();

        let mut slot = Some(Session::open(&board).unwrap());
        let seen = |slot: &Option<Session>| slot.as_ref().unwrap().histories.last.same.compared;
        let none = json!([]);
        for _ in 0..2 {
            assert_eq!(log_with(&mut slot, 50, |_| {})["uncommitted"], none);
            assert_eq!(seen(&slot), 1);
        }
        call(&mut slot, "rail.add", json!({"name": "VCC", "id": "vcc"}));
        let rail = json!([{"path": "rails/vcc.json", "change": "created"}]);
        assert_eq!(log_with(&mut slot, 50, |_| {})["uncommitted"], rail);
        std::fs::rename(top.join("object"), &object).unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "three"]);
        assert_eq!(log_with(&mut slot, 50, |_| {})["uncommitted"], none);
        assert_eq!(seen(&slot), 1, "compared again");

        std::fs::write(&big, "* b comment\n".repeat(5_000)).unwrap();
        let changed = json!([{"path": "../lib/library/spice/big.lib", "change": "modified"}]);
        for _ in 0..2 {
            assert_eq!(log_with(&mut slot, 50, |_| {})["uncommitted"], changed);
        }
        std::fs::write(&big, "* a comment\n".repeat(5_000)).unwrap();
        assert_eq!(log_with(&mut slot, 50, |_| {})["uncommitted"], none);
        git(&top.join("lib"), &["init", "-q"]);
        let v = log_with(&mut slot, 50, |_| {});
        assert!(v["uncommitted"].as_array().unwrap().len() > 2, "{v}");
    }

    /// A library no session can use any more is a change too: its folder
    /// gone, or its manifest broken, which leaves its other files as they
    /// were.
    #[test]
    fn a_library_deleted_or_broken_is_uncommitted() {
        let dir = board_and_library(&[("parts", "../lib")]);
        let (board, lib) = (dir.path().join("board"), dir.path().join("lib"));
        std::fs::write(lib.join(MANIFEST), "{").unwrap();
        let broken = vec!["modified ../lib/ryueda.json".to_owned()];
        assert_eq!(changed(&board), (broken.clone(), String::new()));
        // Read from the disk again only where it changed there.
        let mut slot = Some(Session::open(&board).unwrap());
        let listed = |slot: &mut Option<Session>| -> Vec<String> {
            let v = log_with(slot, 50, |_| {});
            let all = v["uncommitted"].as_array().unwrap().iter();
            all.map(|c| {
                format!(
                    "{} {}",
                    c["change"].as_str().unwrap(),
                    c["path"].as_str().unwrap()
                )
            })
            .collect()
        };
        assert_eq!(listed(&mut slot), broken);
        let kept = |slot: &Option<Session>| slot.as_ref().unwrap().histories.last.disk.len();
        assert_eq!(kept(&slot), 0, "written just now");
        let symbol = lib.join("library/symbols/r.json");
        let age = |at: &Path| {
            let then = std::time::SystemTime::now() - 2 * SETTLED;
            let f = std::fs::File::options().write(true).open(at).unwrap();
            f.set_modified(then).unwrap();
        };
        age(&symbol);
        for _ in 0..2 {
            assert_eq!(listed(&mut slot), broken);
            assert_eq!(kept(&slot), 1);
        }
        std::fs::write(&symbol, "{}").unwrap();
        let more = [
            &broken[..],
            &["modified ../lib/library/symbols/r.json".to_owned()],
        ]
        .concat();
        let mut now = listed(&mut slot);
        now.sort();
        let mut more = more;
        more.sort();
        assert_eq!(now, more);
        std::fs::remove_dir_all(&lib).unwrap();
        let (v, date) = changed(&board);
        assert!(
            v.contains(&"deleted ../lib/ryueda.json".to_owned()),
            "{v:?}"
        );
        assert!(v.contains(&"deleted ../lib/library/symbols/r.json".to_owned()));
        assert!(v.iter().all(|c| c.starts_with("deleted ../lib/")), "{v:?}");
        assert_eq!(date, "");
    }

    /// This repository's commits say nothing of a library in a repository
    /// of its own inside it, committed as a submodule or not; and one out
    /// of the repository is neither used nor listed.
    #[test]
    fn a_library_of_another_repository_is_never_read_as_this_ones() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().join("repo");
        let (board, sub) = (top.join("board"), top.join("sub"));
        for lib in [&sub, &sub.join("lib"), &dir.path().join("far")] {
            manifest(lib, ProjectKind::Library, &[]);
            library_in(lib);
        }
        manifest(
            &board,
            ProjectKind::Design,
            &[
                ("sub", "../sub"),
                ("below", "../sub/lib"),
                ("far", "../../far"),
            ],
        );
        for at in [&sub, &top] {
            git(at, &["init", "-q"]);
            git(at, &["add", "."]);
            git(at, &["commit", "-q", "-m", "one"]);
        }
        let (v, date) = changed(&board);
        for p in ["../sub/ryueda.json", "../sub/lib/library/symbols/r.json"] {
            assert!(v.contains(&format!("created {p}")), "{v:?}");
        }
        assert!(v.iter().all(|c| c.starts_with("created ../sub/")), "{v:?}");
        assert_eq!(date, "");
        // Nor is it in a revision: missing there, the rest still read.
        let r = revision(&board, "HEAD").unwrap();
        for alias in ["sub", "below", "far"] {
            let e = r.aliases[&Id::parse(alias, "t").unwrap()]
                .as_ref()
                .unwrap_err();
            assert_eq!(e.code, Code::LibraryMissing, "{alias}");
        }
        // A submodule not checked out is an empty folder of this one's.
        std::fs::remove_dir_all(&sub).unwrap();
        std::fs::create_dir(&sub).unwrap();
        assert_eq!(changed(&board), (vec![], "2026-01-01".to_owned()));
    }

    /// A committed library whose folder has become a link, to a copy or
    /// out of the repository, isn't what the commit has.
    #[cfg(unix)]
    #[test]
    fn a_library_through_a_symlink_is_never_read_as_committed() {
        let dir = board_and_library(&[("parts", "../lib")]);
        let (top, board) = (dir.path(), dir.path().join("board"));
        std::fs::rename(top.join("lib"), top.join("copy")).unwrap();
        std::os::unix::fs::symlink("copy", top.join("lib")).unwrap();
        let (v, date) = changed(&board);
        assert!(
            v.contains(&"created ../lib/ryueda.json".to_owned()),
            "{v:?}"
        );
        assert_eq!(date, "");
    }

    #[test]
    fn outside_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        manifest(dir.path(), ProjectKind::Design, &[]);
        assert_eq!(
            revision(dir.path(), "HEAD").unwrap_err().code,
            Code::NotAGitRepo
        );
    }

    #[test]
    fn project_files_are_what_a_session_tracks() {
        for f in [
            "ryueda.json",
            ".gitattributes",
            "erc.json",
            "lint.json",
            "parts.json",
            "style.json",
            "designs/d.json",
            "rails/r.json",
            "classes/c.json",
            "blocks/b/block.json",
            "blocks/b/layout.json",
            "blocks/b/components/c.json",
            "library/standards.json",
            "library/symbols/r.json",
            "library/models/r.step",
            "boards/b/board.json",
            "boards/b/placements/s1.u1.json",
            "boards/b/keepouts/k1.json",
            "boards/b/drawings/d1.json",
            "boards/b/pours/p1.json",
            "boards/b/channels/usb.json",
            "boards/b/documents/fab.json",
        ] {
            assert!(project_file(f), "{f}");
        }
        for f in [
            "README",
            "designs/x/d.json",
            "blocks/b/components/x/c.json",
            "library/a/b/c.json",
            "boards/b.json",
            "boards/b/other/x.json",
            "boards/b/notes.json",
            "boards/b/placements/x/o.json",
        ] {
            assert!(!project_file(f), "{f}");
        }
        for f in [
            "ryupdm.json",
            "properties/d.json",
            "releases/d/A.json",
            "releases/d/A.obsolete.json",
        ] {
            assert!(project_file(f), "{f}");
        }
        for f in [
            "properties/x/y.json",
            "releases/d.json",
            "releases/d/x/A.json",
        ] {
            assert!(!project_file(f), "{f}");
        }
    }
}
