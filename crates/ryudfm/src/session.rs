//! A loaded project, kept fresh against the files, and the boards read
//! from it. Before every request the session checks each file it depends
//! on (the manifest, `.gitattributes` and everything under `boards/`), or
//! in a daemon those file events name (ryucad 34.B), as ryucad's and
//! ryueda's do, and loads the project again when any changed.
//! It keeps every file's bytes, so the activity log's snapshots and the
//! boards' inputs cost no reading.
//!
//! Boards read are kept by their input's hash and step, the eight most
//! recently used, so `inspect` and `render` after the first read cost
//! milliseconds, and so do the shapes they build; and so is each board's
//! copper (`copper`), built on first use.

use crate::codes;
use crate::error::{Code, Error, Result};
use crate::project::{BOARDS, GITATTRIBUTES, MANIFEST, Project};
use crate::source::relative;
use ryu_board::model::Board;
use ryu_session::fresh::{Files, Fresh, Stamps};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How many boards a session keeps read.
pub const KEPT: usize = 8;

pub struct Session {
    root: PathBuf,
    project: Project,
    /// The files as last read and, in a daemon, the watch that narrows
    /// their checks (ryucad 34.B).
    fresh: Fresh,
    /// Boards read, most recently used first, by input hash and step.
    boards: Vec<(String, Arc<Board>)>,
    coppers: Vec<(String, Arc<crate::copper::CopperBoard>)>,
}

/// `rel` (relative to the project, with `/`) as a path under `root`.
pub fn path_of(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s))
}

fn listed(root: &Path) -> Vec<(PathBuf, std::fs::Metadata)> {
    Project::tracked(root)
        .into_iter()
        .map(|(rel, m)| (path_of(root, &rel), m))
        .collect()
}

/// The files directly in a project's folder that a session reads.
const ROOT: [&str; 2] = [MANIFEST, GITATTRIBUTES];

/// Whether `rel` (relative, with `/`) has the shape of a file
/// [`Project::tracked`] lists, given a manifest: the manifest,
/// `.gitattributes`, or any file under `boards/` at any depth (a board's
/// file and its input, an archive or a folder's files).
pub fn tracks(rel: &str) -> bool {
    let p: Vec<&str> = rel.split('/').collect();
    if p.iter().any(|s| s.is_empty()) {
        return false;
    }
    match p.as_slice() {
        [f] => ROOT.contains(f),
        [b, _, ..] => *b == BOARDS,
        _ => false,
    }
}

/// What a project's session tracks, for the daemon's file events (ryucad
/// 34.B): [`Project::tracked`]'s files, [`tracks`]'s shapes, the root
/// files read through their links, and events kept for the root files
/// and anything under `boards/`. Inputs are committed inside the
/// project, so nothing is read from outside it.
impl ryu_session::fresh::Tracked for crate::Dfm {
    const NAME: &'static str = <crate::Dfm as ryu_session::Product>::NAME;
    const ROOT_FILES: &'static [&'static str] = &ROOT;

    fn listed(root: &Path) -> Result<Vec<(PathBuf, std::fs::Metadata)>> {
        Ok(listed(root))
    }

    fn tracks(rel: &str) -> bool {
        tracks(rel)
    }

    fn keep(rel: &str) -> bool {
        ROOT.contains(&rel) || rel.split('/').next() == Some(BOARDS)
    }
}

fn load(root: &Path, stamps: &Stamps) -> Result<Project> {
    let files = stamps.snapshot();
    if !files.contains_key(MANIFEST) {
        return Err(Error::new(
            Code::ProjectNotFound,
            format!("{} has no {MANIFEST}", root.display()),
        )
        .with("path", root));
    }
    Project::load_from(root, &files)
}

impl Session {
    /// Loads the project at `root`.
    pub fn open(root: &Path) -> Result<Session> {
        let fresh = Fresh::open::<crate::Dfm>(root)?;
        let project = load(root, fresh.stamps())?;
        Ok(Session {
            root: root.to_path_buf(),
            project,
            fresh,
            boards: Vec::new(),
            coppers: Vec::new(),
        })
    }

    /// The session, watching its folder for file events with its markers
    /// in `markers` (outside the project): a daemon's (ryucad 34.B). Each
    /// request then checks only the files events name, and every file
    /// every [`ryu_session::fresh::RESCAN`]. `RYUDFM_NO_WATCH`, or a
    /// folder that can't be watched, checks every file on every request.
    pub fn with_watch(mut self, markers: &Path) -> Session {
        self.fresh
            .watch::<crate::Dfm>(markers, ryu_session::fresh::RESCAN);
        self
    }

    /// The session with `watch`, or why it has none.
    #[cfg(test)]
    pub(crate) fn watched(
        mut self,
        watch: std::result::Result<ryu_session::fresh::Watch, String>,
    ) -> Session {
        self.fresh
            .set_watch::<crate::Dfm>(watch, ryu_session::fresh::RESCAN);
        self
    }

    /// The watch's counts, for `daemon status`; `None` in process.
    pub fn watch_status(&self) -> Option<serde_json::Value> {
        self.fresh.status()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// Brings the session up to date with the files, returning those that
    /// changed (relative, with `/`) and how.
    pub fn refresh_changes(&mut self) -> Result<Vec<(String, &'static str)>> {
        // Boards' inputs are committed inside the project: nothing is read
        // from outside its folder.
        let changes = self.fresh.check::<crate::Dfm>(false)?;
        if !changes.is_empty() {
            let loaded = load(&self.root, self.fresh.stamps());
            self.project = self.fresh.loaded(loaded, &changes)?;
        }
        Ok(changes)
    }

    /// Takes in what this session just wrote.
    pub fn reload(&mut self) -> Result<()> {
        self.refresh_changes().map(drop)
    }

    /// Reads the project again from the files as they are, every one
    /// checked, though none changed: a write taken back left the session
    /// holding what it would have made.
    pub(crate) fn reread(&mut self) -> Result<()> {
        let changes = self.fresh.check_all::<crate::Dfm>()?;
        let loaded = load(&self.root, self.fresh.stamps());
        self.project = self.fresh.loaded(loaded, &changes)?;
        Ok(())
    }

    /// Every file the project's state depends on, as last read.
    pub fn snapshot(&self) -> Files {
        Files::clone(&self.fresh.stamps().snapshot())
    }

    /// [`Self::snapshot`], shared: a pointer, where the caller only reads
    /// it (a write's files before and after, for the activity log).
    pub fn files(&self) -> std::sync::Arc<Files> {
        self.fresh.stamps().snapshot()
    }

    /// Board `id` read, from the session's boards when its input and step
    /// were read before; refused as the board's file or input fails, or
    /// as the reader refuses the job.
    pub fn board(&mut self, id: &str) -> Result<Arc<Board>> {
        let entry = self.project.board(id)?;
        let (file, input) = entry.ready()?;
        let key = format!("{}\0{}", entry.hash.as_deref().expect("ready"), file.step);
        if let Some(b) = recall(&mut self.boards, &key) {
            return Ok(b);
        }
        let board = Arc::new(read(input, id, &file.step)?);
        remember(&mut self.boards, key, Arc::clone(&board));
        Ok(board)
    }

    /// How many boards the session keeps read.
    pub fn boards_kept(&self) -> usize {
        self.boards.len()
    }

    /// Board `id`'s copper, built on first use and kept as its board is:
    /// by input hash and step, the eight most recently used.
    pub fn copper(&mut self, id: &str) -> Result<Arc<crate::copper::CopperBoard>> {
        let key = {
            let entry = self.project.board(id)?;
            let (file, _) = entry.ready()?;
            format!("{}\0{}", entry.hash.as_deref().expect("ready"), file.step)
        };
        if let Some(c) = recall(&mut self.coppers, &key) {
            return Ok(c);
        }
        let board = self.board(id)?;
        let c = Arc::new(crate::copper::CopperBoard::new(board));
        remember(&mut self.coppers, key, Arc::clone(&c));
        Ok(c)
    }

    /// How many boards' copper the session keeps.
    pub fn coppers_kept(&self) -> usize {
        self.coppers.len()
    }
}

/// The board kept under `key`, moved to the front.
fn recall<T>(kept: &mut Vec<(String, Arc<T>)>, key: &str) -> Option<Arc<T>> {
    let i = kept.iter().position(|(k, _)| k == key)?;
    let found = kept.remove(i);
    let b = Arc::clone(&found.1);
    kept.insert(0, found);
    Some(b)
}

/// Keeps `board` under `key` in front, and no more than [`KEPT`].
fn remember<T>(kept: &mut Vec<(String, Arc<T>)>, key: String, board: Arc<T>) {
    kept.insert(0, (key, board));
    kept.truncate(KEPT);
}

/// Reads an input's job with `step` as the board step: a job that can't
/// be read is refused with the reader's code, naming the board.
pub fn read(input: &crate::input::Input, id: &str, step: &str) -> Result<Board> {
    let options = crate::odb::ReadOptions {
        step: Some(step.to_owned()),
        ..Default::default()
    };
    input
        .job(id)
        .and_then(|job| crate::odb::read(&job, &options))
        .map_err(|e| codes::error(&e).with("board", id))
}

/// Deletes the file at `path`, and the folders under `root` that leaves
/// empty: undoing an import takes its board's folder too. The delete is
/// noted for a daemon's watch, as writes are (`ryu_doc::source`), so the
/// next narrowed check takes it whatever events say (#263, #1221).
pub fn remove_file(root: &Path, path: &Path) -> Result<()> {
    crate::source::keep_found(path)?;
    std::fs::remove_file(path).map_err(|e| Error::io(path, &e))?;
    crate::source::note_removed(path);
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
    Ok(())
}

/// Every file the project's state depends on, read now: what undo checks
/// a revert against.
pub fn current(root: &Path) -> Result<Files> {
    listed(root)
        .into_iter()
        .map(|(path, _)| {
            let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, &e))?;
            Ok((relative(root, &path), bytes.into()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{BOARD_FILE, BoardFile, Format, InputRef, Manifest, SourceInfo};
    use crate::source::write_atomic;

    /// A project holding every kind of file a session lists and some it
    /// doesn't: `.gitattributes` linked from outside (Unix), an archive
    /// input, a folder input, a stray file under `boards/`, and files
    /// outside `boards/`.
    fn every_kind(root: &Path, outside: &Path) {
        let m = Manifest {
            project: crate::id::ProjectId::from_bytes([1; 16]),
            default_unit: crate::units::Unit::Mm,
        };
        write_atomic(&root.join(MANIFEST), m.to_text()).unwrap();
        for (rel, text) in [
            ("boards/a/board.json", "{}"),
            ("boards/a/input.tgz", "tgz"),
            ("boards/b/board.json", "{}"),
            ("boards/b/input/odb/matrix/matrix", "m"),
            ("boards/stray.json", "{}"),
            ("README.md", "r"),
            ("other/z.json", "{}"),
        ] {
            let p = path_of(root, rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let attributes = outside.join("gitattributes");
        std::fs::write(&attributes, "*.json text eol=lf\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&attributes, root.join(GITATTRIBUTES)).unwrap();
        #[cfg(not(unix))]
        std::fs::copy(&attributes, root.join(GITATTRIBUTES)).unwrap();
    }

    #[test]
    fn tracks_and_keep_agree_with_what_a_session_lists() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        every_kind(&root, outside.path());
        assert_eq!(
            ryu_session::fresh::disagreements::<crate::Dfm>(&root).unwrap(),
            Vec::<String>::new()
        );
        let rels: Vec<String> = Project::tracked(&root)
            .into_iter()
            .map(|(r, _)| r)
            .collect();
        for f in [
            GITATTRIBUTES,
            "boards/b/input/odb/matrix/matrix",
            "boards/stray.json",
        ] {
            assert!(rels.contains(&f.to_owned()), "{f}: {rels:?}");
        }
        for f in ["README.md", "other/z.json"] {
            assert!(!rels.contains(&f.to_owned()), "{f}: {rels:?}");
        }
        assert!(tracks("boards/a/input.tgz") && !tracks("boards") && !tracks("boards//x"));
    }

    /// A project of its manifest and `.gitattributes`, and a markers
    /// folder beside it.
    fn bare() -> (tempfile::TempDir, PathBuf, tempfile::TempDir) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let m = Manifest {
            project: crate::id::ProjectId::from_bytes([1; 16]),
            default_unit: crate::units::Unit::Mm,
        };
        write_atomic(&root.join(MANIFEST), m.to_text()).unwrap();
        std::fs::write(root.join(GITATTRIBUTES), "*.json text eol=lf\n").unwrap();
        (d, root, tempfile::tempdir().unwrap())
    }

    #[test]
    fn a_watched_session_checks_only_what_events_name() {
        let (_d, root, marks) = bare();
        let mut s = Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m"));
        // The watch started: every file once, then only what events name.
        assert!(s.refresh_changes().unwrap().is_empty());
        assert!(s.refresh_changes().unwrap().is_empty());
        std::fs::write(root.join(GITATTRIBUTES), "*.json text eol=lf\n# outside\n").unwrap();
        assert_eq!(
            s.refresh_changes().unwrap(),
            [(GITATTRIBUTES.to_owned(), "modified")]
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
        let (_d, root, _marks) = bare();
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
    }

    #[test]
    fn a_session_that_cant_watch_checks_every_file_and_says_why() {
        let (_d, root, _marks) = bare();
        let mut s = Session::open(&root)
            .unwrap()
            .watched(Err("off for the test".into()));
        std::fs::write(root.join(GITATTRIBUTES), "# replaced\n").unwrap();
        assert_eq!(
            s.refresh_changes().unwrap(),
            [(GITATTRIBUTES.to_owned(), "modified")]
        );
        let w = s.watch_status().unwrap();
        assert_eq!(w["watching"], false, "{w}");
        assert_eq!(w["unavailable"], "off for the test", "{w}");
        assert!(Session::open(&root).unwrap().watch_status().is_none());
    }

    /// `.gitattributes` reached through a link, the link replaced by an
    /// identical one (as `git checkout` does): events name it, and the
    /// watched check reads it through the link as a full check would. An
    /// edit to the link's target outside the project is seen only by the
    /// next full check (60 s), as in ryucad, ryueda and ryuplm.
    #[cfg(unix)]
    #[test]
    fn a_linked_root_file_replaced_is_read_through_its_link() {
        let (_d, root, marks) = bare();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("gitattributes");
        std::fs::copy(root.join(GITATTRIBUTES), &target).unwrap();
        std::fs::remove_file(root.join(GITATTRIBUTES)).unwrap();
        std::os::unix::fs::symlink(&target, root.join(GITATTRIBUTES)).unwrap();
        let mut s = Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m"));
        assert!(s.refresh_changes().unwrap().is_empty());
        std::fs::remove_file(root.join(GITATTRIBUTES)).unwrap();
        std::os::unix::fs::symlink(&target, root.join(GITATTRIBUTES)).unwrap();
        assert!(s.refresh_changes().unwrap().is_empty());
        assert!(s.files().contains_key(GITATTRIBUTES));
        assert_eq!(s.watch_status().unwrap()["narrowed_checks"], 1);
    }

    /// A file removed is noted for the watch, as a file written is: on
    /// macOS FSEvents may hand over the next request's marker before the
    /// delete's event (#263), and a narrowed check would keep its stamp
    /// (#1221's review).
    #[test]
    fn a_removed_file_is_noted_for_the_watch() {
        crate::source::note_writes();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("boards/b/board.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}").unwrap();
        remove_file(&root, &file).unwrap();
        let noted = crate::source::take_written(std::slice::from_ref(&root));
        assert!(noted.contains(&file), "{noted:?}");
    }

    /// A watched session whose events name nothing still sees a board
    /// this process removed: the delete is noted, and the narrowed check
    /// takes it.
    #[test]
    fn a_board_removed_is_gone_without_file_events() {
        let (_d, root, marks) = bare();
        let file = root.join("boards/b/board.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "x").unwrap();
        let blind = ryu_session::fresh::Watch::start(&root, &marks.path().join("m"), |_| false);
        let mut s = Session::open(&root).unwrap().watched(blind);
        let _ = s.refresh_changes();
        assert!(s.files().contains_key("boards/b/board.json"));
        remove_file(&root, &file).unwrap();
        let _ = s.refresh_changes();
        assert!(
            !s.files().contains_key("boards/b/board.json"),
            "the removed board is still stamped"
        );
    }

    #[test]
    fn removing_a_file_takes_the_folders_it_empties() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let deep = root.join("boards/b/input/matrix/matrix");
        std::fs::create_dir_all(deep.parent().unwrap()).unwrap();
        std::fs::write(&deep, "m").unwrap();
        std::fs::write(root.join("boards/b/board.json"), "{}").unwrap();
        remove_file(root, &deep).unwrap();
        assert!(!root.join("boards/b/input").exists());
        assert!(root.join("boards/b").exists());
        remove_file(root, &root.join("boards/b/board.json")).unwrap();
        assert!(!root.join("boards").exists());
        assert!(root.exists());
    }

    #[test]
    fn the_most_recently_used_are_kept() {
        let mut kept: Vec<(String, Arc<u32>)> = Vec::new();
        for n in 0..10u32 {
            remember(&mut kept, n.to_string(), Arc::new(n));
        }
        assert_eq!(kept.len(), KEPT);
        assert_eq!(recall(&mut kept, "0"), None);
        assert_eq!(recall(&mut kept, "2").as_deref(), Some(&2));
        assert_eq!(kept[0].0, "2");
        remember(&mut kept, "x".into(), Arc::new(99));
        assert!(kept.iter().any(|(k, _)| k == "2"));
        assert!(!kept.iter().any(|(k, _)| k == "3"));
    }

    #[test]
    fn boards_are_read_once_per_input() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let m = Manifest {
            project: crate::id::ProjectId::from_bytes([1; 16]),
            default_unit: crate::units::Unit::Mm,
        };
        write_atomic(&root.join(crate::project::MANIFEST), m.to_text()).unwrap();
        let tgz = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/minimal-clean.tgz"),
        )
        .unwrap();
        for id in ["a", "b"] {
            let file = BoardFile {
                name: id.into(),
                input: InputRef {
                    path: "input.tgz".into(),
                    blake3: crate::input::archive_hash(&tgz),
                    format: Format::Odb,
                    container: crate::input::Container::Tgz,
                },
                step: "pcb".into(),
                source: SourceInfo {
                    version: "8.1".into(),
                    application: None,
                },
            };
            let dir = root.join("boards").join(id);
            write_atomic(&dir.join(BOARD_FILE), file.to_text()).unwrap();
            write_atomic(&dir.join("input.tgz"), &tgz).unwrap();
        }
        let mut s = Session::open(root).unwrap();
        let a = s.board("a").unwrap();
        assert!(Arc::ptr_eq(&a, &s.board("a").unwrap()));
        // The same input and step: one board read.
        assert!(Arc::ptr_eq(&a, &s.board("b").unwrap()));
        assert_eq!(s.boards_kept(), 1);
        let c = s.copper("a").unwrap();
        assert!(Arc::ptr_eq(&c, &s.copper("b").unwrap()));
        assert!(Arc::ptr_eq(&c.board, &a));
        assert_eq!(s.coppers_kept(), 1);
        assert_eq!(s.copper("c").map(|_| ()).unwrap_err().code, Code::NotFound);
        assert_eq!(s.board("c").unwrap_err().code, Code::NotFound);
    }
}
