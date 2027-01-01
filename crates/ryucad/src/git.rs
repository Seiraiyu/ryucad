//! The project's Git history, read-only: the commits that touched the
//! project (or one part), what is uncommitted, files as `HEAD` has them,
//! the whole project at any revision, and a merge in progress (its step,
//! each side's commit and the files Git left unmerged). ryucad never
//! writes to Git; committing, and marking files resolved, stay with the
//! agent or user.

use crate::activity::Files;
use crate::error::Result;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

pub use ryu_git::repo::{
    Branch, MergeState, Revision, Step, Unmerged, Worktree, not_a_repo, same_text,
};

/// ryucad's layout: the files at its root, everything under `parts/`,
/// `releases/`, `imports/`, `annotations/` and `templates/`.
impl ryu_git::Layout for crate::Cad {
    const NAME: &'static str = "ryucad";
    const MANIFEST: &'static str = crate::doc::project::MANIFEST;
    const ROOT_FILES: &'static [&'static str] = &crate::doc::project::ROOT_FILES;
    const FOLDERS: &'static [&'static str] = &crate::doc::project::FOLDERS;
    fn project_file(rel: &str) -> bool {
        crate::doc::project::project_file(rel)
    }
}

/// A project's repository, and where the project sits in it.
pub type Repo = ryu_git::Repo<crate::Cad>;

/// The ryucad projects of the repository holding `here` that a merge in
/// progress concerns: every folder with a `ryucad.json` in `HEAD` or in
/// the commit being merged that the work tree still has, sorted. Empty,
/// at once, when Git is in no merge (as for every ordinary commit).
pub fn merging_projects(here: &Path) -> Result<Vec<std::path::PathBuf>> {
    ryu_git::merging_projects::<crate::Cad>(here)
}

/// The folders (`""`, or ending in `/`) the project at `repo`'s prefix
/// was in at the merge's base and that a side of the merge moved it from.
/// Git without rename detection (`merge.renames=false`) leaves a file one
/// side moved and the other changed there, unmerged (#2886). None where
/// the base has the project where it is now; a copy both sides still have
/// is another project's folder.
///
/// The folder is known by the project's ID, `project`. Many projects have
/// none (a project gets one with its first PDM data): then it is the
/// folder without one whose files the side that moved it has here, by how
/// many are the same bytes, then by how many have the same path. Of
/// folders that can't be told apart, all: any may be this project's. Also
/// whether they were known by the ID: a match by files may be a project
/// made from the same start as this one.
///
/// It can go once ryu-git finds a project's folder at a commit itself.
pub(crate) fn moved_from(
    repo: &Repo,
    state: &MergeState,
    project: Option<&str>,
) -> Result<(Vec<String>, bool)> {
    let Some(base) = &state.base else {
        return Ok((Vec::new(), false));
    };
    // The project a commit has in a folder: none, or its ID if it has one.
    let at = |commit: &str, folder: &str| -> Result<Option<Option<String>>> {
        let path = format!("{folder}{}", crate::doc::project::MANIFEST);
        Ok(repo.file_at(commit, &path)?.map(|bytes| {
            let v: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            v["project"].as_str().map(str::to_owned)
        }))
    };
    let mine = |id: &Option<String>| id.is_none() || id.as_deref() == project;
    if at(base, repo.prefix())?.is_some_and(|id| mine(&id)) {
        return Ok((Vec::new(), false));
    }
    let files = |commit: &str, folder: &str| -> Result<Files> {
        let all = repo.files_at(commit, folder)?;
        Ok(all
            .into_iter()
            .filter(|(p, _)| p.contains('/') && crate::doc::project::project_file(p))
            .map(|(p, b)| (p, b.into()))
            .collect())
    };
    let (mut known, mut alike) = (Vec::new(), Vec::new());
    for folder in repo.projects_at(base)? {
        let Some(id) = at(base, &folder)?.filter(mine) else {
            continue;
        };
        let mut best = (0, 0);
        for side in [&state.ours, &state.theirs] {
            if at(side, &folder)?.is_some() || at(side, repo.prefix())?.is_none() {
                continue;
            }
            if id.is_some() {
                known.push(folder.clone());
                break;
            }
            let (then, now) = (files(base, &folder)?, files(side, repo.prefix())?);
            let same = then.iter().filter(|(p, b)| now.get(*p) == Some(*b));
            let paths = then.keys().filter(|p| now.contains_key(*p));
            best = best.max((same.count(), paths.count()));
        }
        if best > (0, 0) {
            alike.push((best, folder));
        }
    }
    if !known.is_empty() {
        return Ok((known, true));
    }
    let most = alike.iter().map(|x| x.0).max();
    alike.retain(|x| Some(x.0) == most);
    Ok((alike.into_iter().map(|x| x.1).collect(), false))
}

/// A folder the project was in before it moved, which holds files of a
/// project still.
pub(crate) struct Left {
    /// By path in that folder.
    pub files: Vec<String>,
    /// The folder, by path from the project now (`../cad/`).
    pub folder: String,
    /// Whether the folder's `ryucad.json` had this project's ID. Else it
    /// had none, and the commit that brought the project here moved it
    /// from there, by its files.
    pub known: bool,
}

/// What Git holds in folders the project was in before it moved, and the
/// project doesn't have as it is there (#2903): a cherry-pick or a merge
/// puts a part the other branch added in the old folder, with no conflict.
/// A folder with part files and no `ryucad.json` is not enough, as test
/// data or a library may be one: the history of `HEAD` has to show the
/// project there, which is read only when there is such a folder. What
/// Git can't read (a partial clone) is not warned of.
pub(crate) fn left_where_it_was(repo: &Repo, working: &Files) -> Result<Vec<Left>> {
    use crate::doc::project::{MANIFEST, project_file};
    let staged = repo.staged_paths();
    let mut folders = std::collections::BTreeSet::new();
    for path in staged.iter().filter(|p| p.ends_with(".json")) {
        for (i, _) in path.match_indices("parts/") {
            let (folder, rel) = path.split_at(i);
            if (folder.is_empty() || folder.ends_with('/')) && project_file(rel) {
                folders.insert(folder);
            }
        }
    }
    folders.remove(repo.prefix());
    for path in &staged {
        if let Some(folder) = path.strip_suffix(MANIFEST) {
            folders.remove(folder);
        }
    }
    if folders.is_empty() {
        return Ok(Vec::new());
    }
    let id = |bytes: &[u8]| -> Option<String> {
        let v: Value = serde_json::from_slice(bytes).ok()?;
        v["project"].as_str().map(str::to_owned)
    };
    let project = working.get(MANIFEST).and_then(|b| id(b));
    let folders: Vec<String> = folders.into_iter().map(str::to_owned).collect();
    let mut out = Vec::new();
    let past = repo.past(&folders, |b| id(b).map(|i| Some(i) == project));
    let mut was: BTreeMap<String, bool> = past.held.iter().map(|f| (f.clone(), true)).collect();
    for came in &past.came {
        if let Some(folder) = came_from(repo, came, project.as_deref())
            && came.gone.contains(&folder)
        {
            was.entry(folder).or_insert(false);
        }
    }
    for (folder, known) in was {
        let Ok(staged) = repo.staged_in(&folder) else {
            continue;
        };
        let files: Vec<String> = staged
            .into_iter()
            .filter(|(rel, b)| !working.get(rel).is_some_and(|w| same_text(w, b)))
            .map(|(rel, _)| rel)
            .collect();
        if !files.is_empty() {
            out.push(Left {
                files,
                folder: crate::validate::path_from(repo.prefix(), &folder),
                known,
            });
        }
    }
    Ok(out)
}

/// The folder with no ID the commit `came` moved the project from: the
/// one whose files it has here ([`moved_from`]), if that is only one and
/// the commit left none of them there. `None` where it can't be told.
fn came_from(repo: &Repo, came: &ryu_git::repo::Came, project: Option<&str>) -> Option<String> {
    let state = MergeState {
        step: Step::Merge,
        ours: came.at.clone(),
        theirs: came.at.clone(),
        base: Some(came.before.clone()),
    };
    let (folders, false) = moved_from(repo, &state, project).ok()? else {
        return None;
    };
    let [folder] = &folders[..] else {
        return None;
    };
    let stayed = repo.files_at(&came.at, folder).ok()?;
    let moved = !stayed.keys().any(|p| crate::doc::project::project_file(p));
    moved.then(|| folder.clone())
}

/// The repository holding the project at `root`, or `not_a_git_repo`.
pub fn repo(root: &Path) -> Result<Repo> {
    ryu_git::repo::repo(root)
}

/// The project at `root` as `rev` has it: `not_a_git_repo` outside a
/// repository, `rev_not_found` for a revision it doesn't have.
pub fn revision(root: &Path, rev: &str) -> Result<Revision> {
    ryu_git::repo::revision::<crate::Cad>(root, rev)
}

/// What a commit of the index would get wrong about releases, for every
/// ryucad project the index holds (a folder with a `ryucad.json`): each
/// project's folder in the work tree with ryupdm's commit guard findings
/// (`ryupdm::check::staged`), those with none left out. Nothing outside a
/// repository.
pub fn release_guard(
    here: &Path,
) -> Result<Vec<(std::path::PathBuf, Vec<ryupdm::check::Finding>)>> {
    ryupdm::release::guard_for::<ryupdm::cad::Cad>(here)
}

/// The GitHub owner and repository a remote URL names, from
/// `ryu-review` (plan 8.A).
pub use ryu_review::github_repo;

/// Names a file in a daemon's environment: while there is one, a walk of
/// the history for `history.log` waits once it is made, having written
/// `<file>.waiting`. For tests of who waits for a walk; read once.
pub const TEST_HOLD_VAR: &str = "RYUCAD_TEST_HOLD_HISTORY";

fn test_hold() {
    static FILE: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    if let Some(file) = FILE.get_or_init(|| std::env::var_os(TEST_HOLD_VAR).map(Into::into))
        && file.exists()
    {
        // no session: a test's own file, beside the one it named.
        let _ = std::fs::write(file.with_extension("waiting"), "");
        while file.exists() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// How many commits `history.log` gives unless told.
pub(crate) const HISTORY: usize = 50;

/// The commits a walk of the history from `head` found that touch the
/// project, or its folder `under`: at most `limit` of them.
#[derive(Debug)]
pub(crate) struct Walk {
    head: String,
    under: Option<String>,
    limit: usize,
    commits: Vec<Value>,
    /// Whether another walk from `head` would find the same: not in a
    /// shallow clone, whose history can grow under commits it has.
    lasting: bool,
}

impl Walk {
    /// Walks the history. `walked` is called once it has.
    fn make(
        repo: &Repo,
        head: &str,
        under: Option<&str>,
        limit: usize,
        walked: impl FnOnce(),
    ) -> Result<Walk> {
        // Asked before the walk and after it: a clone completed meanwhile
        // was walked as far as it went before (as #2613).
        let whole = !repo.is_shallow();
        let commits = repo.log_from(head, under, limit)?;
        walked();
        Ok(Walk {
            head: head.to_owned(),
            under: under.map(str::to_owned),
            limit,
            commits,
            lasting: whole && !repo.is_shallow(),
        })
    }

    /// The first `limit` commits from `head` that touch `under`, if this
    /// walk was of those and went far enough.
    fn answer(&self, head: &str, under: Option<&str>, limit: usize) -> Option<Vec<Value>> {
        let far = limit <= self.limit || self.commits.len() < self.limit;
        (self.head == head && self.under.as_deref() == under && far)
            .then(|| self.commits.iter().take(limit).cloned().collect())
    }

    /// Its size: the commits, and the files each says it changed.
    fn rows(&self) -> usize {
        let files = |c: &Value| c["files"].as_array().map_or(0, Vec::len);
        self.commits.iter().map(|c| 1 + files(c)).sum()
    }
}

/// The walks a session keeps for `history.log`: for a part few commits
/// touch, a walk is of the whole history (3 s for 50,000 commits).
/// Commits never change, so neither does a walk from one.
#[derive(Debug, Default)]
pub(crate) struct Walks {
    /// Walks from the head last walked from, the latest made last.
    kept: Vec<Arc<Walk>>,
    /// The walk made before the lock for the request being answered,
    /// which takes it, whether or not it is kept.
    made: Option<Arc<Walk>>,
}

impl Walks {
    /// How many rows ([`Walk::rows`]) the kept walks have between them.
    const ROWS: usize = 20_000;

    /// The walks to look in before making one without the lock; one made
    /// for an earlier request that never took it is let go of.
    pub(crate) fn known(&mut self) -> Vec<Arc<Walk>> {
        self.made = None;
        self.kept.clone()
    }

    /// Takes in the walk made for the request about to be answered.
    pub(crate) fn put(&mut self, walk: Arc<Walk>) {
        self.keep(walk.clone());
        self.made = Some(walk);
    }

    fn keep(&mut self, walk: Arc<Walk>) {
        if !walk.lasting {
            return;
        }
        self.kept
            .retain(|w| w.head == walk.head && w.under != walk.under);
        self.kept.push(walk);
        let mut rows = 0;
        let fit = |w: &&Arc<Walk>| {
            rows += w.rows();
            rows <= Self::ROWS
        };
        let n = self.kept.iter().rev().take_while(fit).count();
        self.kept.drain(..self.kept.len() - n);
    }

    /// The commits asked for, walked to unless a walk here has them.
    fn commits(
        &mut self,
        repo: &Repo,
        head: &str,
        under: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Value>> {
        let made = self.made.take();
        if let Some(c) = made
            .iter()
            .chain(&self.kept)
            .find_map(|w| w.answer(head, under, limit))
        {
            return Ok(c);
        }
        let walk = Arc::new(Walk::make(repo, head, under, limit, test_hold)?);
        self.keep(walk.clone());
        Ok(walk.commits.clone())
    }
}

/// A part's folder in the project.
fn part_folder(part: &str) -> String {
    format!("parts/{part}")
}

/// The walk `history.log` will need, made before it takes the daemon's
/// lock; `None` where `known` has it, and for a part that isn't there.
/// Whatever goes wrong here, [`history`] meets again and says.
pub(crate) fn walk_ahead(
    root: &Path,
    known: &[Arc<Walk>],
    part: Option<&str>,
    limit: usize,
) -> Option<Arc<Walk>> {
    let under = part.map(part_folder);
    let under = under.as_deref();
    if under.is_some_and(|u| !root.join(u).is_dir()) {
        return None;
    }
    let repo = repo(root).ok()?;
    let mut walk = None;
    // Again where someone committed during a walk, which `history` would
    // otherwise make again with the lock held.
    for _ in 0..3 {
        let head = repo.head_commit()?;
        if known
            .iter()
            .chain(&walk)
            .any(|w| w.answer(&head, under, limit).is_some())
        {
            break;
        }
        walk = Some(Arc::new(
            Walk::make(&repo, &head, under, limit, test_hold).ok()?,
        ));
    }
    walk
}

/// `history.log`: the project's commits (or a part's), and what is
/// uncommitted.
pub(crate) fn history(
    root: &Path,
    files: &Files,
    walks: &mut Walks,
    part: Option<&str>,
    limit: usize,
) -> Result<Value> {
    let Some(repo) = Repo::open(root)? else {
        return Ok(
            json!({"repository": false, "commits": [], "uncommitted": [],
                         "warnings": [not_a_repo(root)]}),
        );
    };
    let under = part.map(part_folder);
    let commits = match repo.head_commit() {
        Some(head) => walks.commits(&repo, &head, under.as_deref(), limit)?,
        None => Vec::new(),
    };
    let mut uncommitted = repo.uncommitted(files)?;
    if let Some(u) = &under {
        let prefix = format!("{u}/");
        uncommitted.retain(|f| f["path"].as_str().is_some_and(|p| p.starts_with(&prefix)));
    }
    Ok(json!({"repository": true, "commits": commits, "uncommitted": uncommitted, "warnings": []}))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testing::{call, fresh};

    #[test]
    fn github_remotes() {
        let want = Some(("acme".to_owned(), "widget".to_owned()));
        for url in [
            "https://github.com/acme/widget.git",
            "https://github.com/acme/widget",
            "https://github.com/acme/widget/",
            "git@github.com:acme/widget.git",
            "ssh://git@github.com/acme/widget.git",
        ] {
            assert_eq!(github_repo(url), want, "{url}");
        }
        for url in [
            "https://gitlab.com/acme/widget",
            "git@github.com:acme",
            "https://github.com/acme/wid get",
            "/srv/widget.git",
        ] {
            assert_eq!(github_repo(url), None, "{url}");
        }
    }

    #[test]
    fn origin_and_branch_of_a_clone() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = ryupdm::git_env::isolated()
                .args(args)
                .current_dir(dir.path())
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        let repo = Repo::open(dir.path()).unwrap().unwrap();
        assert_eq!(repo.origin_url(), None);
        assert_eq!(repo.branch().unwrap().as_deref(), Some("main"));
        git(&["remote", "add", "origin", "git@github.com:acme/widget.git"]);
        git(&["checkout", "-q", "-b", "feature/arm"]);
        let repo = Repo::open(dir.path()).unwrap().unwrap();
        assert_eq!(
            repo.origin_url().as_deref(),
            Some("git@github.com:acme/widget.git")
        );
        assert_eq!(repo.branch().unwrap().as_deref(), Some("feature/arm"));
    }
    use crate::error::Code;
    use crate::session::Session;
    use std::path::PathBuf;
    use std::process::Command;

    /// `git`, reading neither the user's config nor the system's: where
    /// the installers registered ryucad's drivers, or Git for Windows set
    /// `core.autocrlf`, tests would merge and check out otherwise.
    pub(crate) fn git_command() -> Command {
        let mut git = ryupdm::git_env::isolated();
        git.env(
            "GIT_CONFIG_GLOBAL",
            std::env::temp_dir().join("ryucad-no-gitconfig"),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1");
        git
    }

    /// Runs git in `dir` with a fixed identity.
    pub(crate) fn git(dir: &Path, args: &[&str]) {
        let st = git_command()
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            st.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&st.stderr)
        );
    }

    fn files(root: &Path) -> Files {
        crate::activity::snapshot(root).unwrap()
    }

    #[test]
    fn crlf_is_lf() {
        assert!(same_text(b"a\r\nb\r\n", b"a\nb\n"));
        assert!(!same_text(b"a\nb", b"a\nc"));
    }

    /// `super::history` with no walk known.
    fn history(root: &Path, files: &Files, part: Option<&str>, limit: usize) -> Result<Value> {
        super::history(root, files, &mut Walks::default(), part, limit)
    }

    /// A project whose first commit has the parts `p` and `q`, and `n`
    /// more commits that touch neither.
    fn walked(n: usize) -> (tempfile::TempDir, Session) {
        let (dir, mut s) = fresh();
        for part in ["p", "q"] {
            call(&mut s, "part.create", json!({"part": part})).unwrap();
        }
        git(dir.path(), &["init", "-q", "-b", "main"]);
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "parts"]);
        for _ in 0..n {
            let args = ["commit", "-q", "--allow-empty", "-m", "nothing"];
            git(dir.path(), &args);
        }
        (dir, s)
    }

    fn subjects(v: &Value) -> Vec<&str> {
        let commits = v["commits"].as_array().unwrap().iter();
        commits.map(|c| c["subject"].as_str().unwrap()).collect()
    }

    /// `history.log` walks before it takes the daemon's lock, and not
    /// twice from one head: a walk put wrong where it is kept is what the
    /// answer says. A new head is walked from afresh.
    #[test]
    fn walks_are_made_before_the_lock_and_kept() {
        let (dir, s) = walked(3);
        let mut slot = Some(s);
        let asked = |part: &str| crate::proto::Request::HistoryLog {
            part: Some(part.into()),
            limit: None,
        };
        let mut ask = |part: &str| {
            let ready = crate::server::prepare(&mut slot, &asked(part)).unwrap()();
            let s = slot.as_mut().unwrap();
            ready(s);
            let made = s.caches_mut().walks_mut().made.is_some();
            let v = call(s, "history.log", json!({"part": part})).unwrap();
            assert!(s.caches_mut().walks_mut().made.is_none());
            (made, v, s.caches_mut().walks_mut().kept.clone())
        };
        let (made, v, kept) = ask("p");
        assert!(made, "nothing was walked before the lock");
        assert_eq!((subjects(&v), kept.len()), (vec!["parts"], 1));
        let (made, _, kept) = ask("p");
        assert!(!made, "the same walk was made twice");
        assert_eq!(kept.len(), 1);
        assert_eq!(ask("q").2.len(), 2);
        // A part that isn't there is refused with no walk.
        assert!(walk_ahead(dir.path(), &[], Some("r"), 50).is_none());

        std::fs::write(dir.path().join("parts/p/note.txt"), "x").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "on p"]);
        let (made, v, kept) = ask("p");
        assert!(made);
        assert_eq!(subjects(&v), ["on p", "parts"]);
        assert_eq!(kept.len(), 1, "the old head's walks stayed");
    }

    /// What is kept answers what a fresh walk would, for any limit.
    #[test]
    fn a_kept_walk_answers_no_more_than_it_knows() {
        let (dir, _s) = walked(0);
        for n in 0..3 {
            std::fs::write(dir.path().join("parts/p/note.txt"), format!("{n}")).unwrap();
            git(dir.path(), &["add", "."]);
            git(dir.path(), &["commit", "-q", "-m", &format!("p{n}")]);
        }
        let repo = repo(dir.path()).unwrap();
        let head = repo.head_commit().unwrap();
        let mut walks = Walks::default();
        for limit in [2, 1, 3, 0, 4, 9, 50, 2] {
            for part in [Some("p"), None, Some("q")] {
                let under = part.map(part_folder);
                let got = walks.commits(&repo, &head, under.as_deref(), limit);
                let want = repo.log(under.as_deref(), limit).unwrap();
                assert_eq!(got.unwrap(), want, "{part:?} {limit}");
            }
        }
        // The walks kept stay within their size, the latest first.
        let big = |under: &str, files: usize| {
            Arc::new(Walk {
                head: head.clone(),
                under: Some(under.into()),
                limit: 50,
                commits: vec![json!({"files": vec![0; files]})],
                lasting: true,
            })
        };
        walks.keep(big("a", Walks::ROWS / 2));
        walks.keep(big("b", Walks::ROWS / 2));
        let kept: Vec<_> = walks.kept.iter().map(|w| w.under.as_deref()).collect();
        assert_eq!(kept, [Some("b")]);
        walks.keep(big("c", Walks::ROWS));
        assert!(walks.kept.is_empty());
    }

    /// A shallow clone's walk answers its own request and isn't kept,
    /// not even where the clone was completed during the walk.
    #[test]
    fn a_shallow_clones_walk_is_not_kept() {
        let (dir, _s) = walked(2);
        let from = format!("file://{}", dir.path().display());
        let to = tempfile::tempdir().unwrap();
        git(to.path(), &["clone", "-q", "--depth", "1", &from, "c"]);
        let root = to.path().join("c");
        let repo = repo(&root).unwrap();
        let head = repo.head_commit().unwrap();
        let mut walks = Walks::default();
        walks.put(walk_ahead(&root, &[], Some("p"), 50).unwrap());
        assert!(walks.made.is_some() && walks.kept.is_empty());

        let complete = || git(&root, &["fetch", "-q", "--unshallow"]);
        let walk = Walk::make(&repo, &head, Some("parts/p"), 50, complete).unwrap();
        assert_eq!(walk.commits[0]["subject"], "nothing");
        walks.put(Arc::new(walk));
        assert!(walks.kept.is_empty(), "a cut-off walk was kept");
        walks.made = None;
        let v = super::history(&root, &files(&root), &mut walks, Some("p"), 50).unwrap();
        assert_eq!(subjects(&v), ["parts"]);
        assert_eq!(walks.kept.len(), 1);
    }

    #[test]
    fn outside_a_repository_there_is_no_history() {
        let (dir, _s) = fresh();
        let v = history(dir.path(), &files(dir.path()), None, 10).unwrap();
        assert_eq!(v["repository"], false);
        assert_eq!(v["warnings"][0]["code"], "not_a_git_repo");
    }

    #[test]
    fn a_shallow_clone_has_the_history_it_holds() {
        // CI checkouts and many agents' clones stop after a commit or so.
        let dir = tempfile::tempdir().unwrap();
        let full = dir.path().join("full");
        std::fs::create_dir(&full).unwrap();
        git(&full, &["init", "-q", "-b", "main"]);
        crate::server::init(&full, None).unwrap();
        git(&full, &["add", "."]);
        git(&full, &["commit", "-q", "-m", "init"]);
        let mut s = Session::open(&full).unwrap();
        for part in ["a", "b"] {
            call(&mut s, "part.create", serde_json::json!({"part": part})).unwrap();
            git(&full, &["add", "."]);
            git(&full, &["commit", "-q", "-m", &format!("part {part}")]);
        }
        let url = format!("file://{}", full.display());
        git(
            dir.path(),
            &["clone", "-q", "--depth", "1", &url, "shallow"],
        );
        let root = dir.path().join("shallow");
        let v = history(&root, &files(&root), None, 10).unwrap();
        let subjects: Vec<&str> = v["commits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["subject"].as_str().unwrap())
            .collect();
        assert_eq!(subjects, ["part b"]);
    }

    #[test]
    fn a_revision_holds_ryupdm_files() {
        let (dir, _s) = fresh();
        let root = dir.path();
        git(root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("ryupdm.json"), "{}").unwrap();
        std::fs::create_dir_all(root.join("parts/p")).unwrap();
        std::fs::write(root.join("parts/p/properties.json"), "{}").unwrap();
        std::fs::create_dir_all(root.join("releases/p")).unwrap();
        std::fs::write(root.join("releases/p/A.json"), "{}").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-q", "-m", "pdm"]);
        let repo = repo(root).unwrap();
        let r = repo.revision("HEAD").unwrap();
        assert_eq!(r.files, files(root));
        assert!(r.files.contains_key("ryupdm.json"));
        assert!(r.files.contains_key("parts/p/properties.json"));
        assert!(r.files.contains_key("releases/p/A.json"));
        // A record changed and one never added are what a commit would
        // leave out.
        std::fs::write(root.join("releases/p/A.json"), "{ }").unwrap();
        std::fs::write(root.join("releases/p/B.json"), "{}").unwrap();
        assert_eq!(
            repo.unstaged(&files(root)).unwrap(),
            ["releases/p/A.json", "releases/p/B.json"]
        );
    }

    #[test]
    fn commits_that_touch_the_project_or_a_part() {
        // The project sits in a subfolder of the repository.
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        git(top, &["init", "-q", "-b", "main"]);
        std::fs::write(top.join("README"), "hi").unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "readme"]);
        let root = top.join("cad");
        std::fs::create_dir(&root).unwrap();
        crate::server::init(&root, None).unwrap();
        let mut s = Session::open(&root).unwrap();
        call(&mut s, "part.create", serde_json::json!({"part": "a"})).unwrap();
        call(&mut s, "part.create", serde_json::json!({"part": "b"})).unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "two parts"]);
        call(
            &mut s,
            "feature.add",
            serde_json::json!({"part": "b", "type": "sphere", "id": "s", "params": {"radius": 1}}),
        )
        .unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "a sphere in b\n\nwith a body"]);
        std::fs::write(top.join("README"), "unrelated").unwrap();
        git(top, &["commit", "-q", "-am", "readme again"]);
        // Uncommitted: an edit, and a new part.
        call(
            &mut s,
            "feature.edit",
            serde_json::json!({"part": "b", "id": "s", "params": {"radius": 2}}),
        )
        .unwrap();
        call(&mut s, "part.create", serde_json::json!({"part": "c"})).unwrap();

        let v = history(&root, &files(&root), None, 10).unwrap();
        let subjects: Vec<&str> = v["commits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["subject"].as_str().unwrap())
            .collect();
        assert_eq!(subjects, ["a sphere in b", "two parts"]);
        assert_eq!(
            v["commits"][0]["files"],
            json!([{"path": "parts/b/features/s.json", "change": "created"},
                   {"path": "parts/b/part.json", "change": "modified"}])
        );
        assert_eq!(v["commits"][0]["author"], "Test");
        assert_eq!(
            v["uncommitted"],
            json!([{"path": "parts/b/features/s.json", "change": "modified"},
                   {"path": "parts/c/part.json", "change": "created"}])
        );
        let a = history(&root, &files(&root), Some("a"), 10).unwrap();
        assert_eq!(a["commits"].as_array().unwrap().len(), 1);
        assert_eq!(a["uncommitted"], json!([]));
        let one = history(&root, &files(&root), None, 1).unwrap();
        assert_eq!(one["commits"].as_array().unwrap().len(), 1);
        // HEAD's copy of a file, for repairs.
        let repo = Repo::open(&root).unwrap().unwrap();
        let committed = repo.head_file("parts/b/features/s.json").unwrap().unwrap();
        assert!(String::from_utf8(committed).unwrap().contains("1 mm"));
        assert_eq!(repo.head_file("parts/c/part.json").unwrap(), None);
    }

    #[test]
    fn the_project_at_any_revision() {
        // The project sits in a subfolder, beside files that aren't its.
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        git(top, &["init", "-q", "-b", "main"]);
        let root = top.join("cad");
        std::fs::create_dir(&root).unwrap();
        crate::server::init(&root, None).unwrap();
        let mut s = Session::open(&root).unwrap();
        call(&mut s, "part.create", serde_json::json!({"part": "a"})).unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "a"]);
        let first = files(&root);
        call(
            &mut s,
            "feature.add",
            serde_json::json!({"part": "a", "type": "sphere", "id": "s", "params": {"radius": 1}}),
        )
        .unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "a sphere"]);
        std::fs::write(top.join("README"), "not the project's").unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "readme"]);
        let r = revision(&root, "HEAD~2").unwrap();
        assert_eq!(r.files, first);
        assert_eq!(revision(&root, "HEAD").unwrap().files, files(&root));
        // A commit that leaves the project alone has the same tree.
        assert_eq!(
            revision(&root, "HEAD").unwrap().tree,
            revision(&root, "HEAD~1").unwrap().tree
        );
        assert_ne!(r.tree, revision(&root, "HEAD").unwrap().tree);
        assert_eq!(r.commit.len(), 40);
        assert_eq!(revision(&root, &r.commit).unwrap().files, first);
        assert_eq!(revision(&root, "main~2").unwrap().tree, r.tree);
        // The files load as the project did then.
        let then = crate::doc::project::Project::load_from(&root, &r.files).unwrap();
        assert!(
            then.parts[&crate::part::part_id("a").unwrap()]
                .features
                .is_empty()
        );
        for bad in ["nowhere", "HEAD~9", "0123456789abcdef"] {
            let e = revision(&root, bad).unwrap_err();
            assert_eq!(
                (e.code, e.details["rev"].as_str()),
                (Code::RevNotFound, Some(bad))
            );
        }
        let outside = tempfile::tempdir().unwrap();
        assert_eq!(
            revision(outside.path(), "HEAD").unwrap_err().code,
            Code::NotAGitRepo
        );
    }

    /// A repository with a project in `cad/` holding two plain files, and
    /// branch `theirs` that edits the first and deletes the second, while
    /// `main` edits both: a merge leaves both unmerged.
    fn diverged() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().to_path_buf();
        git(&top, &["init", "-q", "-b", "main"]);
        let root = top.join("cad");
        std::fs::create_dir(&root).unwrap();
        crate::server::init(&root, None).unwrap();
        let f = |name: &str, text: &str| {
            let p = root.join("parts/p/features").join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        f("x.json", "a\n");
        f("y.json", "y\n");
        std::fs::write(top.join("README"), "outside\n").unwrap();
        git(&top, &["add", "."]);
        git(&top, &["commit", "-q", "-m", "base"]);
        git(&top, &["checkout", "-q", "-b", "theirs"]);
        f("x.json", "b\n");
        std::fs::remove_file(root.join("parts/p/features/y.json")).unwrap();
        std::fs::write(top.join("README"), "theirs\n").unwrap();
        git(&top, &["commit", "-q", "-am", "theirs"]);
        git(&top, &["checkout", "-q", "main"]);
        f("x.json", "c\n");
        f("y.json", "ours\n");
        std::fs::write(top.join("README"), "ours\n").unwrap();
        git(&top, &["commit", "-q", "-am", "ours"]);
        (dir, root)
    }

    /// Runs git, which may fail.
    fn try_git(dir: &Path, args: &[&str]) -> bool {
        git_command()
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("GIT_EDITOR", "true")
            .output()
            .unwrap()
            .status
            .success()
    }

    #[test]
    fn a_merge_in_progress_and_what_it_left() {
        let (dir, root) = diverged();
        let top = dir.path();
        let repo = Repo::open(&root).unwrap().unwrap();
        assert_eq!(repo.merge_state().unwrap(), None);
        assert!(repo.unmerged().unwrap().is_empty());
        let rev = |r: &str| repo.commit(r).unwrap().id.to_string();
        let (base, ours, theirs) = (rev("main~1"), rev("main"), rev("theirs"));
        assert!(!try_git(top, &["merge", "theirs"]));
        let repo = Repo::open(&root).unwrap().unwrap();
        assert_eq!(
            repo.merge_state().unwrap(),
            Some(MergeState {
                step: Step::Merge,
                ours: ours.clone(),
                theirs: theirs.clone(),
                base: Some(base.clone()),
            })
        );
        // Only the project's files, by path in the project.
        let u = repo.unmerged().unwrap();
        assert_eq!(
            u.keys().collect::<Vec<_>>(),
            ["parts/p/features/x.json", "parts/p/features/y.json"]
        );
        let x = &u["parts/p/features/x.json"];
        assert_eq!(
            (x.base.as_deref(), x.ours.as_deref(), x.theirs.as_deref()),
            (Some(&b"a\n"[..]), Some(&b"c\n"[..]), Some(&b"b\n"[..]))
        );
        let y = &u["parts/p/features/y.json"];
        assert_eq!(
            (y.ours.as_deref(), y.theirs.as_deref()),
            (Some(&b"ours\n"[..]), None)
        );
        git(top, &["merge", "--abort"]);
        assert_eq!(repo.merge_state().unwrap(), None);
        // A cherry-pick merges the picked commit from its parent.
        assert!(!try_git(top, &["cherry-pick", "theirs"]));
        let s = repo.merge_state().unwrap().unwrap();
        assert_eq!(
            (s.step, s.theirs.as_str(), s.base.as_deref()),
            (Step::CherryPick, theirs.as_str(), Some(base.as_str()))
        );
        git(top, &["cherry-pick", "--abort"]);
        // A rebase step replays a commit the same way.
        git(top, &["checkout", "-q", "theirs"]);
        assert!(!try_git(top, &["rebase", "main"]));
        let s = repo.merge_state().unwrap().unwrap();
        assert_eq!(
            (
                s.step,
                s.ours.as_str(),
                s.theirs.as_str(),
                s.base.as_deref()
            ),
            (
                Step::Rebase,
                ours.as_str(),
                theirs.as_str(),
                Some(base.as_str())
            )
        );
        git(top, &["rebase", "--abort"]);
        // A revert merges the parent, from the reverted commit.
        git(top, &["checkout", "-q", "main"]);
        std::fs::write(root.join("parts/p/features/x.json"), "d\n").unwrap();
        git(top, &["commit", "-q", "-am", "after"]);
        assert!(!try_git(top, &["revert", "--no-edit", "main~1"]));
        let s = repo.merge_state().unwrap().unwrap();
        assert_eq!(
            (s.step, s.theirs.as_str(), s.base.as_deref()),
            (Step::Revert, base.as_str(), Some(ours.as_str()))
        );
        git(top, &["revert", "--abort"]);
        // An octopus is refused.
        let git_dir = top.join(".git");
        std::fs::write(git_dir.join("MERGE_HEAD"), format!("{theirs}\n{base}\n")).unwrap();
        assert_eq!(repo.merge_state().unwrap_err().code, Code::MergeUnsupported);
    }

    #[test]
    fn a_merge_concerns_every_project_either_side_has() {
        let (dir, root) = diverged();
        let top = dir.path();
        assert!(merging_projects(top).unwrap().is_empty());
        // A second project, only on theirs, and one only in the work tree.
        git(top, &["checkout", "-q", "theirs"]);
        let other = top.join("deep/other");
        std::fs::create_dir_all(&other).unwrap();
        crate::server::init(&other, None).unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-q", "-m", "another"]);
        git(top, &["checkout", "-q", "main"]);
        let stray = top.join("stray");
        std::fs::create_dir_all(&stray).unwrap();
        crate::server::init(&stray, None).unwrap();
        assert!(!try_git(top, &["merge", "theirs"]));
        let found = merging_projects(&root.join("parts")).unwrap();
        let canon = |p: &Path| p.canonicalize().unwrap();
        assert_eq!(
            found.iter().map(|p| canon(p)).collect::<Vec<_>>(),
            [canon(&root), canon(&other)]
        );
    }

    #[test]
    fn files_the_index_doesnt_hold_as_they_are() {
        let (dir, _s) = fresh();
        let r = dir.path();
        git(r, &["init", "-q"]);
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "one"]);
        let repo = Repo::open(r).unwrap().unwrap();
        assert!(repo.unstaged(&files(r)).unwrap().is_empty());
        // Changed, never added, and not a project file at all.
        std::fs::write(r.join(crate::doc::project::MANIFEST), "{}\n").unwrap();
        std::fs::create_dir_all(r.join("parts/p/features/deeper")).unwrap();
        std::fs::write(r.join("parts/p/features/x.json"), "{}\n").unwrap();
        std::fs::write(r.join("parts/p/features/deeper/y.json"), "{}\n").unwrap();
        assert_eq!(
            repo.unstaged(&files(r)).unwrap(),
            ["parts/p/features/x.json", "ryucad.json"]
        );
        // Of those, only the new file is untracked.
        assert_eq!(
            repo.untracked(&files(r)).unwrap(),
            ["parts/p/features/x.json"]
        );
        // Staged is settled; deleted but still staged isn't.
        git(r, &["add", "ryucad.json"]);
        std::fs::remove_file(r.join(crate::drivers::ATTRIBUTES)).unwrap();
        assert_eq!(
            repo.unstaged(&files(r)).unwrap(),
            [".gitattributes", "parts/p/features/x.json"]
        );
    }

    #[test]
    fn the_worktrees_that_hold_the_project() {
        // The project sits in a subfolder; one worktree's branch has none.
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().join("repo");
        std::fs::create_dir(&top).unwrap();
        git(&top, &["init", "-q", "-b", "main"]);
        let root = top.join("cad");
        std::fs::create_dir(&root).unwrap();
        crate::server::init(&root, None).unwrap();
        git(&top, &["add", "."]);
        git(&top, &["commit", "-q", "-m", "init"]);
        let wt = dir.path().join("wt");
        let w = wt.to_str().unwrap();
        git(&top, &["worktree", "add", "-q", "-b", "arm", w]);
        std::fs::write(wt.join("README"), "arm\n").unwrap();
        git(&wt, &["add", "."]);
        git(&wt, &["commit", "-q", "-m", "on arm"]);
        git(
            &top,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                dir.path().join("bare").to_str().unwrap(),
            ],
        );
        let empty = dir.path().join("empty");
        git(
            &top,
            &["worktree", "add", "-q", "--detach", empty.to_str().unwrap()],
        );
        // On a branch with no commit. `worktree add --orphan` needs Git 2.42
        // (#2495).
        git(&empty, &["checkout", "-q", "--orphan", "nothing"]);
        git(&empty, &["rm", "-r", "-f", "-q", "."]);
        git(&top, &["worktree", "lock", "bare"]);

        let canon = |p: &Path| crate::doc::project::plain(p.canonicalize().unwrap());
        let repo = Repo::open(&root).unwrap().unwrap();
        let all = repo.worktrees().unwrap();
        let roots: Vec<&PathBuf> = all.iter().map(|w| &w.root).collect();
        assert_eq!(
            roots,
            [
                &canon(&root),
                &canon(&dir.path().join("bare/cad")),
                &canon(&wt.join("cad"))
            ]
        );
        let (main, bare, arm) = (&all[0], &all[1], &all[2]);
        assert!(main.main && main.current && !main.locked);
        assert_eq!(main.branch.as_deref(), Some("main"));
        assert_eq!(main.top, canon(&top));
        assert!(!bare.main && !bare.current && bare.locked);
        assert_eq!(bare.branch, None);
        assert_eq!(bare.head, main.head);
        assert_eq!(arm.branch.as_deref(), Some("arm"));
        // Seen from the other worktree, it is the current one.
        let from_arm = Repo::open(&wt.join("cad")).unwrap().unwrap();
        let seen = from_arm.worktrees().unwrap();
        assert_eq!(seen.len(), 3);
        assert!(seen[2].current && !seen[0].current);
        // Either folder names it; anything else is refused.
        assert_eq!(repo.worktree(&wt).unwrap().root, arm.root);
        assert_eq!(repo.worktree(&wt.join("cad")).unwrap().root, arm.root);
        for bad in [
            empty.clone(),
            dir.path().join("nowhere"),
            wt.join("cad/parts"),
        ] {
            let e = repo.worktree(&bad).unwrap_err();
            assert_eq!(e.code, Code::WorktreeNotFound, "{bad:?}");
        }
        // Commits either way, and where they part.
        let (m, a) = (main.head.clone().unwrap(), arm.head.clone().unwrap());
        assert_eq!(repo.ahead_behind(&a, &m).unwrap(), (1, 0));
        assert_eq!(repo.ahead_behind(&m, &a).unwrap(), (0, 1));
        assert_eq!(repo.merge_base(&m, &a).unwrap(), Some(m.clone()));
        assert_eq!(repo.head_commit(), Some(m));
    }

    #[test]
    fn branches_local_and_remote_tracking_with_their_upstreams() {
        let dir = tempfile::tempdir().unwrap();
        let up = dir.path().join("up");
        std::fs::create_dir(&up).unwrap();
        git(&up, &["init", "-q", "-b", "main"]);
        crate::server::init(&up, None).unwrap();
        git(&up, &["add", "."]);
        git(&up, &["commit", "-q", "-m", "init"]);
        git(&up, &["branch", "arm"]);
        git(&up, &["branch", "leg"]);
        let url = format!("file://{}", up.display());
        git(dir.path(), &["clone", "-q", &url, "down"]);
        let down = dir.path().join("down");
        // A local branch tracking origin/leg, and one with no upstream.
        git(&down, &["branch", "--track", "leg", "origin/leg"]);
        git(&down, &["branch", "solo"]);
        let repo = Repo::open(&down).unwrap().unwrap();
        let all = repo.branches().unwrap();
        let seen: Vec<(&str, Option<&str>, Option<&str>)> = all
            .iter()
            .map(|b| (b.name.as_str(), b.remote.as_deref(), b.upstream.as_deref()))
            .collect();
        // Local ones by name, then origin's arm, which has no local
        // branch; origin/HEAD, origin/main and origin/leg aren't listed.
        assert_eq!(
            seen,
            [
                ("leg", None, Some("origin/leg")),
                ("main", None, Some("origin/main")),
                ("solo", None, None),
                ("arm", Some("origin"), None),
            ]
        );
        assert_eq!(all[0].full, "refs/heads/leg");
        assert_eq!(all[3].full, "refs/remotes/origin/arm");
        assert!(
            all.iter()
                .all(|b| Some(&b.head) == repo.head_commit().as_ref())
        );
    }

    #[test]
    fn a_repository_with_no_commits() {
        let (dir, _s) = fresh();
        git(dir.path(), &["init", "-q"]);
        let v = history(dir.path(), &files(dir.path()), None, 10).unwrap();
        assert_eq!(v["repository"], true);
        assert_eq!(v["commits"], json!([]));
        assert_eq!(
            v["uncommitted"],
            json!([{"path": ".gitattributes", "change": "created"},
                   {"path": "ryucad.json", "change": "created"}])
        );
    }
}
