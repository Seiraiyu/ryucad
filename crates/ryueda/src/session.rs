//! A loaded project, kept fresh against the files. Before every request
//! the session checks each file it depends on (the manifest, this
//! project's library, and each alias's library project), or in a daemon
//! those file events name (ryu-session's `Fresh`), as ryucad's does, and
//! loads the project again when any changed. It keeps every file's
//! bytes, so the activity log's snapshots cost no reading.

use crate::error::{Code, Error, Result};
use crate::project::{MANIFEST, Manifest, Project, resolve};
use ryu_session::fresh::{Files, Fresh, Stamps};
use std::path::{Path, PathBuf};

/// Set to `1`, a session holds every board check it answers from a kept
/// state to a fresh one, once a state, and panics with what differs (ryueda
/// 27.A). For ryueda's own tests: it makes each check a whole one.
pub const CHECK_KEPT: &str = "RYUEDA_CHECK_KEPT";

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
    /// The files as last read and, in a daemon, the watch that narrows
    /// their checks (ryueda 7.E, on ryu-session's `Fresh` since ryucad
    /// 34.B): every file every [`ryu_session::fresh::RESCAN`].
    fresh: Fresh,
    /// What a long request's lock-free work made, taken by its answer.
    pub(crate) prepared: Option<Result<serde_json::Value>>,
    /// This machine's catalogues, opened once and kept while their
    /// indexes stand.
    catalogues: Option<crate::parts::Catalogues>,
    /// The last [`REVISIONS`] revisions read ([`Session::at`]), by what
    /// they read, most recently used first.
    #[allow(clippy::type_complexity)]
    pub(crate) revisions: Vec<(String, std::sync::Arc<Project>, std::sync::Arc<Files>)>,
    /// The last `merge.status` answer, by the key it was read at
    /// ([`crate::validate::key`]).
    pub(crate) merge_status: Option<(String, serde_json::Value)>,
    /// The last [`SCENES`] scenes drawn, by their ask and the revisions
    /// they were drawn from, most recently used first.
    pub(crate) scenes: Vec<(String, std::sync::Arc<String>)>,
    /// The last [`LAID`] revision lay-outs, by the revision's key, the
    /// block and the layer, most recently used first.
    pub(crate) laid: Vec<(String, LaidThen)>,
    /// What the compare caches read and laid out afresh (ryucad 51.D,
    /// #1679), which `daemon status` reports: a redraw that kept HEAD
    /// reads nothing.
    pub(crate) reads: Reads,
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
    /// The commits that changed the project, and `history.log`'s work made
    /// before its lock ([`crate::git::ahead`]).
    pub(crate) histories: crate::git::Histories,
    /// The last [`BOARDS`] boards' kept states (ryueda 7.E), most recently
    /// used first, each with the key ([`Session::board_key`]) it was last
    /// carried to.
    pub(crate) lives: Vec<(crate::id::Id, String, crate::board::live::Live)>,
    /// How many times a kept state was built, carried or swapped: with its
    /// key, which check a board's is ([`Session::board_check_state`]).
    checks_made: u64,
    /// Whether every board check answered is held to a fresh one
    /// ([`CHECK_KEPT`]).
    pub(crate) check_kept: bool,
    /// The last kept state so held, by its board and key: once a state.
    held_to_fresh: Option<(crate::id::Id, String)>,
    /// `kept_check_differed` warnings ([`Session::board_check_whole`]) for
    /// the request's answer, taken by it.
    pub(crate) differed: Vec<serde_json::Value>,
    /// How many times a board's check was asked for: a test's count of
    /// the per-op checks a batch skips (ryueda 15.B).
    #[cfg(test)]
    pub(crate) board_checks: usize,
    /// Each board's state before its last write, where keeping it cost
    /// nothing (a rebuild's old state, a certified route's originals), by
    /// the key it was built for (ryueda 8.B, #1189): an undo back to it
    /// is a swap, not a rebuild.
    pub(crate) befores: Vec<(crate::id::Id, String, crate::board::live::Live)>,
    /// A dry run in progress (ryueda 8.A): `Some(None)` before its commit,
    /// `Some(Some(_))` after, holding what [`Session::end_dry`] restores.
    dry: Option<Option<Dry>>,
    /// Whether the request asked for a brief answer (ryueda 8.A, #1170).
    pub(crate) brief: bool,
    /// Whether the request may write DRC errors (`--allow-errors`, ryueda
    /// 15.A), set and cleared beside `brief`.
    pub(crate) allow_errors: bool,
    /// Whether a batch's ops are running (ryueda 15.B): `drc::delta`
    /// answers nothing, the batch's end state being judged once.
    pub(crate) batching: bool,
    /// The last [`NETLISTS`] designs flattened from the working files,
    /// most recently used first: dropped whenever the project is read
    /// again ([`Session::set_project`]).
    netlists: Vec<(crate::id::Id, std::sync::Arc<crate::netlist::Netlist>)>,
    /// The last [`crate::sim::cache::SESSION`] testbench runs, by key,
    /// most recently used first (12.C): a key names every input, so
    /// nothing drops them but newer runs.
    pub(crate) sims: crate::sim::cache::Memo,
    /// The last [`crate::si::cache::SESSION`] channel networks, by key,
    /// most recently used first (ryueda 12.D).
    pub(crate) channels: crate::si::cache::Memo,
    /// What the request's writes spent by phase (#1050), taken by the
    /// daemon into its timings.
    phases: Vec<(&'static str, std::time::Duration)>,
    /// Footprint models' meshes for the 3D board (ryueda 19.F): their
    /// cache and meshers, made the first time a board's models are asked.
    models: std::sync::OnceLock<crate::board::meshcache::Models>,
    /// Each of the last [`BOARDS`] boards' flattened shapes (ryueda
    /// 14.A): those its last scene drew, most recently used first.
    flattened: Vec<(crate::id::Id, crate::board::scene::Flattened)>,
    /// Each of the last [`BOARDS`] boards' scene owners with the key
    /// ([`Session::board_key`]) they were built at (ryueda 19.C): a query
    /// of an unchanged board reuses them rather than gathering 60,000
    /// owners again.
    owners_kept: Vec<(
        crate::id::Id,
        String,
        std::sync::Arc<Vec<crate::board::scene::Owner>>,
    )>,
    /// Each of the last [`BOARDS`] boards' scene tokens (ryueda 14.A, the
    /// owner's choice (a)): the owners' hashes of the last few scenes
    /// answered, so a window's `since` gets only what moved. At any
    /// revision: a token names its content, not where it came from.
    scene_tokens: Vec<(crate::id::Id, crate::board::scene::Tokens)>,
    /// Boards checked at a revision, by `<revision key>\0<board>`, most
    /// recently used first (plan 14.B): a compare's scenes and `diff
    /// --drc` ask the same revision again.
    #[allow(clippy::type_complexity)]
    pub(crate) boards_at: Vec<(
        String,
        Result<Option<std::sync::Arc<crate::board::diff::BoardAt>>>,
    )>,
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
    use crate::import::record::IMPORTS;
    use crate::library::DIR as LIBRARY;
    use crate::pdm::{PROPERTIES, RELEASES};
    use crate::sim::bench::SIMS;
    // Recorded reviews and their checklists (12.F) and comments (19.A):
    // without them here, a file event read the project again without
    // them, and a write after it made one over an ID already taken.
    use crate::comment::COMMENTS;
    use crate::dreview::checklist::CHECKLISTS_DIR;
    use crate::dreview::record::REVIEW;
    // Schematic rules (ryueda 18.D).
    use crate::rulelang::rule::DIR as RULES;
    let p: Vec<&str> = rel.split('/').collect();
    if p.iter().any(|s| s.is_empty() || *s == "..") {
        return false;
    }
    match p.as_slice() {
        [f] => crate::project::ROOT_FILES.contains(f),
        [d, _] => [
            DESIGNS, RAILS, CLASSES, PRESETS, IMPORTS, SIMS, PROPERTIES, LIBRARY, BLOCKS, BOARDS,
            REVIEW, COMMENTS, RULES,
        ]
        .contains(d),
        [d, c, _] if *d == REVIEW => *c == CHECKLISTS_DIR,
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
        crate::project::ROOT_FILES.contains(&rel) || crate::git::FOLDERS.contains(&first)
    }

    fn listed_at(root: &Path, rel: &str) -> Result<Vec<(PathBuf, std::fs::Metadata)>> {
        Ok(listed_at(root, rel))
    }
}

/// How many designs' working netlists a session keeps (#976).
pub const NETLISTS: usize = 4;

/// How many boards' kept states a session keeps.
const BOARDS: usize = 4;

/// How many revisions' boards a session keeps checked (plan 14.B).
const BOARDS_AT: usize = 4;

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

/// The revisions [`Session::at_files`] read from Git and the lay-outs
/// [`Session::laid_at`] made since the session opened: their caches'
/// misses.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Reads {
    pub(crate) revisions: u64,
    pub(crate) lay_outs: u64,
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
        let fresh = Fresh::open::<crate::Eda>(root)?;
        let project = load(root, fresh.stamps(), &*pins)?;
        let pins_key = pins_key(root, &project.manifest);
        Ok(Session {
            root: root.to_path_buf(),
            project,
            fresh,
            prepared: None,
            catalogues: None,
            revisions: Vec::new(),
            merge_status: None,
            scenes: Vec::new(),
            laid: Vec::new(),
            reads: Reads::default(),
            pdm: None,
            pins,
            pins_key,
            fetched: None,
            histories: Default::default(),
            lives: Vec::new(),
            checks_made: 0,
            check_kept: std::env::var_os(CHECK_KEPT).is_some_and(|v| v == "1"),
            held_to_fresh: None,
            differed: Vec::new(),
            #[cfg(test)]
            board_checks: 0,
            flattened: Vec::new(),
            owners_kept: Vec::new(),
            scene_tokens: Vec::new(),
            boards_at: Vec::new(),
            befores: Vec::new(),
            dry: None,
            brief: false,
            allow_errors: false,
            batching: false,
            netlists: Vec::new(),
            sims: Vec::new(),
            channels: Vec::new(),
            phases: Vec::new(),
            models: std::sync::OnceLock::new(),
        })
    }

    /// What a board's shapes and check are kept by: the board's, the
    /// project's, its libraries' and its blocks' revisions.
    fn board_key(&self, board: &crate::id::Id) -> Result<String> {
        board_key_of(&self.project, board).ok_or_else(|| {
            Error::new(Code::BoardNotFound, format!("there is no board {board}"))
                .with("board", board)
        })
    }

    /// The board's check: its kept state ([`crate::board::live::Live`])
    /// carried to the board's, the project's, its libraries' and its
    /// blocks' revisions, or built when the session keeps none.
    pub fn board_check(
        &mut self,
        board: &crate::id::Id,
    ) -> Result<std::sync::Arc<crate::board::drc::BoardCheck>> {
        let c = self.board_check_kept(board)?;
        if self.check_kept {
            self.hold_to_fresh(board, &c)?;
        }
        Ok(c)
    }

    /// Which check `board`'s last was: two alike are the same check, so
    /// what was worked out from it stands. Not the check's own pointer: an
    /// edit takes its shapes from it in place, which a pointer held here,
    /// weak or not, would stop.
    pub(crate) fn board_check_state(&self, board: &crate::id::Id) -> Option<(String, u64)> {
        (self.lives.iter())
            .find(|(id, _, _)| id == board)
            .map(|(_, key, _)| (key.clone(), self.checks_made))
    }

    /// Panics where `board`'s kept check isn't what a fresh one says
    /// ([`CHECK_KEPT`]).
    fn hold_to_fresh(
        &mut self,
        board: &crate::id::Id,
        kept: &crate::board::drc::BoardCheck,
    ) -> Result<()> {
        // `board_check_kept` leaves the board's state first.
        let (id, key, live) = &self.lives[0];
        let state = Some((id.clone(), key.clone()));
        if live.whole() || self.held_to_fresh == state {
            return Ok(());
        }
        let p = &self.project;
        let fresh = crate::board::drc::check(p, &p.boards[board])?;
        let (codes, refs) = differing(kept, &fresh);
        assert!(
            codes.is_empty() && crate::board::live::said(kept) == crate::board::live::said(&fresh),
            "{CHECK_KEPT}: board {board}'s kept check isn't a fresh one's: {codes:?} of {refs:?}\n\
             kept: {}\nfresh: {}",
            serde_json::to_string(&kept.findings).unwrap_or_default(),
            serde_json::to_string(&fresh.findings).unwrap_or_default(),
        );
        self.held_to_fresh = state;
        Ok(())
    }

    /// The pair rule's findings of the board as it is now, from its kept
    /// state, which stays as it was ([`crate::board::live::Live::pair_findings`]).
    pub(crate) fn board_pair_findings(
        &self,
        board: &crate::id::Id,
    ) -> Result<Option<Vec<crate::board::drc::Finding>>> {
        match (
            self.lives.iter().find(|(id, _, _)| id == board),
            self.project.boards.get(board),
        ) {
            (Some((_, _, live)), Some(b)) => live.pair_findings(&self.project, b),
            _ => Ok(None),
        }
    }

    /// [`Session::board_check`] itself.
    fn board_check_kept(
        &mut self,
        board: &crate::id::Id,
    ) -> Result<std::sync::Arc<crate::board::drc::BoardCheck>> {
        #[cfg(test)]
        {
            self.board_checks += 1;
        }
        let key = self.board_key(board)?;
        if let Some(i) = self.lives.iter().position(|(id, _, _)| id == board) {
            // Taken out first: an update that fails leaves no state kept.
            let mut hit = self.lives.remove(i);
            let mut kept = None;
            if hit.1 != key {
                self.checks_made += 1;
                if let Some(j) = self
                    .befores
                    .iter()
                    .position(|(i, k, _)| i == board && *k == key)
                {
                    // An undo back to the state before: taken back, and
                    // the state it leaves kept in its place, for a redo.
                    let _s = crate::profile::stage("live_swap");
                    let back = self.befores.remove(j);
                    kept = Some(std::mem::replace(&mut hit, back));
                } else {
                    let _s = crate::profile::stage("live_update");
                    let p = &self.project;
                    let b = &p.boards[board];
                    let old_key = hit.1.clone();
                    let (_, old) = hit.2.update_keeping(p, b)?;
                    hit.1 = key;
                    kept = old.map(|l| (board.clone(), old_key, l));
                }
            }
            let c = hit.2.check().clone();
            self.lives.insert(0, hit);
            if let Some(k) = kept {
                self.replaced(k);
            }
            return Ok(c);
        }
        let p = &self.project;
        let b = &p.boards[board];
        let _s = crate::profile::stage("live_build");
        let live = crate::board::live::Live::build(p, b)?;
        self.checks_made += 1;
        let c = live.check().clone();
        self.lives.insert(0, (board.clone(), key, live));
        self.lives.truncate(BOARDS);
        Ok(c)
    }

    /// The board's check from scratch, for what writes fabrication files
    /// (#2170): a kept state that was ever edited is dropped and built
    /// again, whatever it says, so a finding an edit lost can't let a
    /// board through. One built whole and not edited since is kept. Where
    /// the dropped one was of this same board and said otherwise, the
    /// request's answer warns so (`kept_check_differed`).
    pub fn board_check_whole(
        &mut self,
        board: &crate::id::Id,
    ) -> Result<std::sync::Arc<crate::board::drc::BoardCheck>> {
        let key = self.board_key(board)?;
        let i = (self.lives.iter())
            .position(|(id, k, live)| id == board && !(*k == key && live.whole()));
        let dropped = i.map(|i| self.lives.remove(i));
        let fresh = self.board_check(board)?;
        if let Some((_, k, live)) = dropped
            && k == key
        {
            let (codes, refs) = differing(live.check(), &fresh);
            if !codes.is_empty() {
                self.differed.push(serde_json::json!({
                    "code": Code::KeptCheckDiffered,
                    "message": format!(
                        "the check kept of board {board} while it was edited said otherwise than one from scratch, for {}: this answer is from the one from scratch, and right; please report it, with the board if you can (https://github.com/Seiraiyu/ryucad/issues)",
                        codes.join(", ")
                    ),
                    "board": board,
                    "codes": codes,
                    "refs": refs,
                }));
            }
        }
        Ok(fresh)
    }

    /// A fork of the board's kept check ([`Session::board_check`], brought
    /// up to date or built first), for a caller to carry to a project it
    /// only proposes (ryueda 23.E: an import's planned boards). The kept
    /// state is left as it was.
    pub fn board_fork(&mut self, board: &crate::id::Id) -> Result<crate::board::live::Live> {
        self.board_check(board)?;
        // `board_check` leaves the board's state first.
        Ok(self.lives[0].2.fork())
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

    /// The board's scene owners from the working files, flattening only
    /// shapes the last scene of this board didn't draw; what is kept
    /// after is only what this scene drew.
    pub fn board_scene_owners(
        &mut self,
        board: &crate::id::Id,
    ) -> Result<Vec<crate::board::scene::Owner>> {
        let shapes = self.board_shapes(board)?;
        let mut kept = match self.flattened.iter().position(|(b, _)| b == board) {
            Some(i) => self.flattened.remove(i).1,
            None => Default::default(),
        };
        let owners = crate::board::scene::owners(&shapes, &mut kept);
        self.flattened.insert(0, (board.clone(), kept));
        self.flattened.truncate(BOARDS);
        Ok(owners)
    }

    /// [`Session::board_scene_owners`], kept while the board, the project,
    /// its libraries and its blocks are unchanged (ryueda 19.C's queries).
    pub fn board_scene_owners_kept(
        &mut self,
        board: &crate::id::Id,
    ) -> Result<std::sync::Arc<Vec<crate::board::scene::Owner>>> {
        let key = self.board_key(board)?;
        if let Some(i) = self.owners_kept.iter().position(|(b, _, _)| b == board) {
            let hit = self.owners_kept.remove(i);
            if hit.1 == key {
                let o = hit.2.clone();
                self.owners_kept.insert(0, hit);
                return Ok(o);
            }
        }
        let owners = std::sync::Arc::new(self.board_scene_owners(board)?);
        self.owners_kept
            .insert(0, (board.clone(), key, owners.clone()));
        self.owners_kept.truncate(BOARDS);
        Ok(owners)
    }

    /// `board`'s scene tokens, made the most recently used.
    pub fn board_scene_tokens(
        &mut self,
        board: &crate::id::Id,
    ) -> &mut crate::board::scene::Tokens {
        let t = match self.scene_tokens.iter().position(|(b, _)| b == board) {
            Some(i) => self.scene_tokens.remove(i).1,
            None => Default::default(),
        };
        self.scene_tokens.insert(0, (board.clone(), t));
        self.scene_tokens.truncate(BOARDS);
        &mut self.scene_tokens[0].1
    }

    /// How many shapes the session keeps flattened for `board`.
    #[cfg(test)]
    pub(crate) fn flattened_len(&self, board: &crate::id::Id) -> usize {
        self.flattened
            .iter()
            .find(|(b, _)| b == board)
            .map_or(0, |(_, f)| f.shapes())
    }

    /// [`Session::at`], with the key it is kept by.
    pub fn at_keyed(&mut self, rev: &str) -> Result<(String, String, std::sync::Arc<Project>)> {
        self.at_files(rev).map(|(c, k, p, _)| (c, k, p))
    }

    /// [`Session::at_keyed`] with the revision's files as written, kept
    /// with its project (plan 14.B): what `diff` and a board compare read.
    #[allow(clippy::type_complexity)]
    pub fn at_files(
        &mut self,
        rev: &str,
    ) -> Result<(
        String,
        String,
        std::sync::Arc<Project>,
        std::sync::Arc<Files>,
    )> {
        let (commit, key) = crate::git::key(&self.root, rev)?;
        if let Some(i) = self.revisions.iter().position(|(k, _, _)| *k == key) {
            let hit = self.revisions.remove(i);
            let (p, f) = (hit.1.clone(), hit.2.clone());
            self.revisions.insert(0, hit);
            return Ok((commit, key, p, f));
        }
        self.reads.revisions += 1;
        let r = crate::git::revision(&self.root, &commit)?;
        let p = std::sync::Arc::new(Project::load_from(
            &self.root,
            &r.files,
            &r.aliases,
            &*self.pins,
        )?);
        let f = std::sync::Arc::new(r.files);
        self.revisions
            .insert(0, (key.clone(), p.clone(), f.clone()));
        self.revisions.truncate(REVISIONS);
        Ok((commit, key, p, f))
    }

    /// Board `board` of the revision `key` names (`then`, from
    /// [`Session::at_keyed`]), checked and its scene's owners built (plan
    /// 14.B): kept, else built and kept, forgetting the least recently
    /// used past [`BOARDS_AT`]. `None` when the revision hasn't the
    /// board; its error when it doesn't check there.
    pub fn board_at(
        &mut self,
        key: &str,
        then: &Project,
        board: &crate::id::Id,
    ) -> Result<Option<std::sync::Arc<crate::board::diff::BoardAt>>> {
        let k = format!("{key}\u{0}{board}");
        if let Some(i) = self.boards_at.iter().position(|(x, _)| *x == k) {
            let hit = self.boards_at.remove(i);
            let r = hit.1.clone();
            self.boards_at.insert(0, hit);
            return r;
        }
        let r = match then.boards.get(board) {
            None => Ok(None),
            Some(b) => crate::board::drc::check(then, b).map(|c| {
                let owners = crate::board::scene::owners(&c.shapes, &mut Default::default());
                Some(std::sync::Arc::new(crate::board::diff::BoardAt {
                    check: std::sync::Arc::new(c),
                    owners: std::sync::Arc::new(owners),
                }))
            }),
        };
        self.boards_at.insert(0, (k, r.clone()));
        self.boards_at.truncate(BOARDS_AT);
        r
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
        self.reads.lay_outs += 1;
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
        self.fresh.stamps().digest()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `files` as this project's, its relative paths (a library's
    /// `../lib`) resolved from its folder wherever this process runs.
    pub fn rooted<'a>(&'a self, files: &'a dyn crate::source::Source) -> crate::source::Rooted<'a> {
        crate::source::Rooted {
            root: &self.root,
            files,
        }
    }

    /// The session's footprint models' meshes (ryueda 19.F): the user's
    /// cache, meshed by the ryucad `mesher::find` finds when first asked.
    pub fn models(&self) -> &crate::board::meshcache::Models {
        self.models
            .get_or_init(crate::board::meshcache::Models::for_user)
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

    /// Notes that a write's phase `name` took `took` (#1050).
    pub(crate) fn phase(&mut self, name: &'static str, took: std::time::Duration) {
        self.phases.push((name, took));
    }

    /// The phases noted since the last call.
    pub(crate) fn take_phases(&mut self) -> Vec<(&'static str, std::time::Duration)> {
        std::mem::take(&mut self.phases)
    }

    /// The session, watching its folder for file events with its markers
    /// in `markers` (outside the project): a daemon's. A folder that can't
    /// be watched, or `RYUEDA_NO_WATCH`, is checked whole on every request,
    /// and so is a project while it reads a library from a folder, which
    /// the watch can't see.
    pub fn with_watch(mut self, markers: &Path) -> Session {
        self.fresh
            .watch::<crate::Eda>(markers, ryu_session::fresh::RESCAN);
        self
    }

    /// The watch's counts, for `daemon status`; `None` in process.
    pub fn watch_status(&self) -> Option<serde_json::Value> {
        self.fresh.status()
    }

    /// Starts a dry run: the request's write is judged and checked as a
    /// real one, but nothing reaches disk, and [`Session::end_dry`] puts
    /// the session back as it was (ryueda 8.A, #1172).
    pub fn begin_dry(&mut self) {
        self.dry = Some(None);
    }

    /// Sets aside a dry run that has written nothing yet (every write is
    /// staged as one, ryueda 15.A), so a request can judge another write
    /// as a dry run of its own; `true` when one was set aside, for
    /// [`Session::resume_dry`]. A dry run that has written keeps going.
    pub(crate) fn suspend_empty_dry(&mut self) -> bool {
        if matches!(self.dry, Some(None)) {
            self.dry = None;
            true
        } else {
            false
        }
    }

    /// Puts back what [`Session::suspend_empty_dry`] set aside.
    pub(crate) fn resume_dry(&mut self, suspended: bool) {
        if suspended {
            self.dry = Some(None);
        }
    }

    /// Starts a dry run inside the one in progress (ryueda 15.A): a write
    /// judged and perhaps refused within a request that is itself staged
    /// dry (the route certificate, each of a search's candidates). Gives
    /// back the outer dry run for [`Session::unnest_dry`]; the session
    /// carries on from the outer run's staged state.
    pub(crate) fn nest_dry(&mut self) -> Option<Option<Dry>> {
        let outer = self.dry.take();
        self.dry = Some(None);
        outer
    }

    /// Ends what [`Session::nest_dry`] began: refused (`keep` false), the
    /// session is put back to the outer run's staged state and the outer
    /// run carries on; kept, the inner run's writes join the outer's, its
    /// boards put aside where the outer put none aside, as a second
    /// commit in one dry request does.
    pub(crate) fn unnest_dry(&mut self, outer: Option<Option<Dry>>, keep: bool) {
        if !keep {
            self.end_dry();
            self.dry = outer;
            return;
        }
        let inner = self.dry.take().flatten();
        self.dry = match (outer.flatten(), inner) {
            (None, inner) => Some(inner),
            (Some(o), None) => Some(Some(o)),
            (Some(mut o), Some(i)) => {
                for k in i.lives {
                    if !o.lives.iter().any(|(id, _, _)| id == &k.0) {
                        o.lives.push(k);
                    }
                }
                for k in i.checks {
                    if !o.checks.iter().any(|(id, _)| id == &k.0) {
                        o.checks.push(k);
                    }
                }
                for k in i.lints {
                    if !o.lints.iter().any(|(id, _)| id == &k.0) {
                        o.lints.push(k);
                    }
                }
                o.unheld.extend(i.unheld);
                o.writes.extend(i.writes);
                let more = same_new(&o.same, i.same);
                o.same.extend(more);
                // The inner run took the session's befores (none, the
                // outer holds them); the outer's stand.
                Some(Some(o))
            }
        };
    }

    /// Whether a dry run is in progress.
    pub fn is_dry(&self) -> bool {
        self.dry.is_some()
    }

    /// In a dry run, the project before it and each put-aside board's
    /// findings before it (ryueda 15.A's `checks`).
    pub(crate) fn dry_before(&self) -> Option<(&Project, DryBoards<'_>)> {
        let d = self.dry.as_ref()?.as_ref()?;
        Some((&d.project, d.checks.iter().map(|(i, c)| (i, c)).collect()))
    }

    /// In a dry run, `board`'s lint before it (ryueda 16.H), if the dry
    /// run put it aside.
    pub(crate) fn dry_lint(&self, board: &crate::id::Id) -> Option<&crate::board::lint::Sums> {
        let d = self.dry.as_ref()?.as_ref()?;
        d.lints.iter().find(|(i, _)| i == board).map(|(_, l)| l)
    }

    /// In a dry run, the boards only documents were written under and
    /// that no other write touched: their findings before are their
    /// findings now (ryueda 20.E). A board another write touched has its
    /// findings before in `checks` (or none kept, in `unheld`), on 21.C's
    /// kept-check model, and a state a rebuild replaced is in `lives`.
    pub(crate) fn dry_same(&self) -> Vec<crate::id::Id> {
        match &self.dry {
            Some(Some(d)) => d
                .same
                .iter()
                .filter(|b| {
                    !d.checks.iter().any(|(i, _)| i == *b)
                        && !d.unheld.contains(b.as_str())
                        && !d.lives.iter().any(|(i, _, _)| i == *b)
                })
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The writes a dry run has judged so far, in order (none outside
    /// one): what [`crate::write::proposed_with`] lays over the files, so
    /// a second commit in one dry request builds on the first's (ryueda
    /// 15.A, as [`Session::snapshot`] reads them).
    pub(crate) fn dry_writes(&self) -> &[(String, Option<std::sync::Arc<[u8]>>)] {
        match &self.dry {
            Some(Some(d)) => &d.writes,
            _ => &[],
        }
    }

    /// Takes `after` as the project without touching disk. Each board the
    /// write touches checks on its kept state, edited in place (ryueda
    /// 21.C: no copy of it first), and its check before is kept beside the
    /// dry run for [`Session::dry_before`]; a touched board the session
    /// holds no state for has one built from the project before. A state a
    /// rebuild or a swap replaces is held by the dry run
    /// ([`Session::board_check`]), and [`Session::end_dry`] puts it back.
    /// An edited state is carried back by the next check, as an undo is.
    pub(crate) fn preview(&mut self, after: Project, written: &[String], writes: DryWrites) {
        // A board only its documents were written under keeps its state
        // (ryueda 20.E): no check, shape or owner reads a document, and
        // its key leaves them out. It is not forked, only named, so
        // `checks` still reports it from the state it keeps.
        let mut touched = std::collections::BTreeSet::new();
        let mut documents = std::collections::BTreeSet::new();
        for p in written {
            let Some((b, rest)) = p.strip_prefix("boards/").and_then(|r| r.split_once('/')) else {
                continue;
            };
            if rest.starts_with("documents/") {
                documents.insert(b.to_owned());
            } else {
                touched.insert(b.to_owned());
            }
        }
        // Boards whose key the write moves (a footprint, block or library
        // they read changed) are touched too, so `dry_before` knows their
        // findings before (ryueda 15.A).
        for b in self.project.boards.keys() {
            if board_key_of(&self.project, b) != board_key_of(&after, b) {
                touched.insert(b.to_string());
            }
        }
        let same_now: Vec<crate::id::Id> = self
            .project
            .boards
            .keys()
            .filter(|b| documents.contains(b.as_str()) && !touched.contains(b.as_str()))
            .filter(|b| after.boards.contains_key(*b))
            .cloned()
            .collect();
        let already: std::collections::BTreeSet<String> = match &self.dry {
            Some(Some(d)) => d.checks.iter().map(|(i, _)| i.to_string()).collect(),
            _ => Default::default(),
        };
        // A state an earlier dry run edited in place is carried back to the
        // project first (ryueda 21.C), so its findings before are the
        // project's, not that dry run's: its write may be this one.
        if !matches!(self.dry, Some(Some(_))) {
            let carry: Vec<crate::id::Id> = self
                .lives
                .iter()
                .filter(|(i, _, _)| touched.contains(i.as_str()))
                .map(|(i, _, _)| i.clone())
                .collect();
            for b in carry {
                // A board that can't be checked keeps no state
                // (`board_check` takes it out): the write's check says why.
                let _ = self.board_check(&b);
            }
        }
        let held: std::collections::BTreeSet<String> =
            self.lives.iter().map(|(i, _, _)| i.to_string()).collect();
        let base = match &self.dry {
            Some(Some(d)) => &d.project,
            _ => &self.project,
        };
        let lint_of = |id: &crate::id::Id, l: &crate::board::live::Live| {
            let _s = crate::profile::stage("lint.before");
            let prefs = base
                .boards
                .get(id)
                .map(|b| crate::board::lint::prefs(base, b))
                .unwrap_or_default();
            crate::board::lint::Sums::of(l.check(), &prefs)
        };
        // Its lint before, summed (ryueda 16.H).
        let mut lints: Vec<(crate::id::Id, crate::board::lint::Sums)> = self
            .lives
            .iter()
            .filter(|(i, _, _)| touched.contains(i.as_str()) && !already.contains(i.as_str()))
            .map(|(i, _, l)| (i.clone(), lint_of(i, l)))
            .collect();
        // Each touched board's findings before, by pointer: not the check,
        // which held would make the board's update copy its connectivity.
        // Those past the cap too, so the write's delta doesn't count a
        // finding the cap cut before and lists after as added.
        let mut checks: Vec<(crate::id::Id, crate::board::drc::Found)> = self
            .lives
            .iter()
            .filter(|(i, _, _)| touched.contains(i.as_str()) && !already.contains(i.as_str()))
            .map(|(i, _, l)| (i.clone(), l.check().uncapped()))
            .collect();
        // A touched board the session keeps no state for has it built from
        // the project before the dry run, so its findings before are known.
        let mut built = Vec::new();
        for (b, files) in &base.boards {
            if touched.contains(b.as_str())
                && !held.contains(b.as_str())
                && !already.contains(b.as_str())
                && let (Some(key), Ok(live)) = (
                    board_key_of(base, b),
                    crate::board::live::Live::build(base, files),
                )
            {
                lints.push((b.clone(), lint_of(b, &live)));
                built.push((b.clone(), key, live));
            }
        }
        for (b, key, live) in built {
            checks.push((b.clone(), live.check().uncapped()));
            self.lives.insert(0, (b, key, live));
        }
        // What the dry run leaves no state for: every touched board the
        // session held none for before it.
        let unheld: std::collections::BTreeSet<String> =
            touched.difference(&held).cloned().collect();
        // A second commit in one dry request keeps the first's originals.
        let (
            project,
            lives,
            mut all_checks,
            mut all_unheld,
            writes,
            befores,
            mut same,
            mut all_lints,
        ) = match self.dry.take() {
            Some(Some(d)) => {
                let mut all = d.writes;
                all.extend(writes);
                self.project = after;
                (
                    d.project, d.lives, d.checks, d.unheld, all, d.befores, d.same, d.lints,
                )
            }
            // The states kept for undo are put aside with the rest: a
            // board checked in the dry run keeps its state before in
            // `befores`, which the dry run must not leave behind (15.A).
            _ => (
                std::mem::replace(&mut self.project, after),
                Vec::new(),
                Vec::new(),
                Default::default(),
                writes,
                std::mem::take(&mut self.befores),
                Vec::new(),
                Vec::new(),
            ),
        };
        all_checks.extend(checks);
        all_lints.extend(lints);
        all_unheld.extend(unheld);
        let more = same_new(&same, same_now);
        same.extend(more);
        self.netlists.clear();
        self.dry = Some(Some(Dry {
            project,
            lives,
            checks: all_checks,
            unheld: all_unheld,
            writes,
            befores,
            same,
            lints: all_lints,
        }));
    }

    /// A board state an update replaced: held by a dry run that previewed
    /// a write (its first per board: the state before the dry run), else
    /// kept for an undo ([`Session::keep_before`]).
    fn replaced(&mut self, entry: (crate::id::Id, String, crate::board::live::Live)) {
        if let Some(Some(d)) = &mut self.dry {
            if !d.lives.iter().any(|(i, _, _)| i == &entry.0) {
                d.lives.push(entry);
            }
            return;
        }
        self.keep_before(entry);
    }

    /// Makes a dry run real (ryueda 8.A's route certificate): the proposed
    /// project and each touched board's checked state are kept, what was
    /// put aside is kept for an undo, and the writes the dry run judged are given
    /// back for the caller to put on disk ([`crate::write::keep`]). `None`
    /// when no dry write was previewed.
    pub(crate) fn keep_dry(&mut self) -> Option<DryWrites> {
        match self.dry.take() {
            Some(Some(d)) => {
                self.befores = d.befores;
                // What the dry run put aside is the state before the
                // write: kept for an undo (ryueda 8.B).
                let _s = crate::profile::stage("dry.keep_before");
                for entry in d.lives {
                    self.keep_before(entry);
                }
                Some(d.writes)
            }
            _ => None,
        }
    }

    /// Keeps `entry` as its board's state before, if it and the board's
    /// state now fit [`LIVE_KEEP_BYTES`] together; a board keeps one.
    fn keep_before(&mut self, entry: (crate::id::Id, String, crate::board::live::Live)) {
        // What goes is dropped off the request's path (ryueda 21.C: a
        // board's state is the copper, its layout and its check, a
        // quarter of a second to free on the scale board).
        let mut gone = Vec::new();
        let mut i = 0;
        while i < self.befores.len() {
            if self.befores[i].0 == entry.0 {
                gone.push(self.befores.remove(i));
            } else {
                i += 1;
            }
        }
        let now = self
            .lives
            .iter()
            .find(|(i, _, _)| i == &entry.0)
            .map_or(0, |(_, _, l)| l.weight());
        if now + entry.2.weight() <= LIVE_KEEP_BYTES {
            self.befores.insert(0, entry);
            while self.befores.len() > BOARDS {
                gone.extend(self.befores.pop());
            }
        } else {
            gone.push(entry);
        }
        drop_later(gone);
    }

    /// Puts back what [`Session::preview`] put aside.
    pub fn end_dry(&mut self) {
        if let Some(Some(d)) = self.dry.take() {
            self.befores = d.befores;
            self.project = d.project;
            self.netlists.clear();
            // A touched board the session kept no state for before keeps
            // none now: what the dry run built is the proposed board's.
            let mut gone = Vec::new();
            let mut i = 0;
            while i < self.lives.len() {
                if d.unheld.contains(self.lives[i].0.as_str()) {
                    gone.push(self.lives.remove(i));
                } else {
                    i += 1;
                }
            }
            drop_later(gone);
            // A state the dry run replaced comes back; one it edited in
            // place is carried back by the board's next check.
            for (id, key, live) in d.lives {
                self.lives.retain(|(i, _, _)| i != &id);
                self.lives.insert(0, (id, key, live));
            }
            self.lives.truncate(BOARDS);
        }
        self.dry = None;
    }

    /// The project read again: what was derived from the old one goes.
    fn set_project(&mut self, project: Project) {
        self.project = project;
        self.netlists.clear();
    }

    /// Brings the session up to date with the files, returning those that
    /// changed (relative, with `/`) and how.
    pub fn refresh_changes(&mut self) -> Result<Vec<(String, &'static str)>> {
        // A library read from a folder: its files are only seen by a full
        // check. The check (the watch's named files, or every file with its
        // walk) and how many files it read, apart (#1050).
        let outside = reads_outside(&self.project.manifest);
        let t = std::time::Instant::now();
        let changes = self.fresh.check::<crate::Eda>(outside)?;
        self.phase("refresh.scan", t.elapsed());
        for _ in 0..self.fresh.stamps().last_reads() {
            self.phase("refresh.reads", std::time::Duration::ZERO);
        }
        if !changes.is_empty() {
            let loaded = load(&self.root, self.fresh.stamps(), &*self.pins);
            let project = self.fresh.loaded(loaded, &changes)?;
            self.set_project(project);
            self.pins_key = pins_key(&self.root, &self.project.manifest);
        } else {
            let key = pins_key(&self.root, &self.project.manifest);
            if key != self.pins_key {
                self.set_project(load(&self.root, self.fresh.stamps(), &*self.pins)?);
                self.pins_key = key;
            }
        }
        Ok(changes)
    }

    /// Reads the project again over the same files: what resolves its
    /// pins may have changed (a fetch into the dependency cache).
    pub(crate) fn reload_pins(&mut self) -> Result<()> {
        self.set_project(load(&self.root, self.fresh.stamps(), &*self.pins)?);
        self.pins_key = pins_key(&self.root, &self.project.manifest);
        Ok(())
    }

    /// Reads the project again from the files as they are, every one
    /// checked, though none changed: a write that stopped left the session
    /// holding what it would have made.
    pub(crate) fn reread(&mut self) -> Result<()> {
        let changes = self.fresh.check_all::<crate::Eda>()?;
        let loaded = load(&self.root, self.fresh.stamps(), &*self.pins);
        let project = self.fresh.loaded(loaded, &changes)?;
        self.set_project(project);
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
        self.adopt_with(Some(project), written)
    }

    /// [`Self::adopt`] of the session's own project (a dry run kept).
    pub(crate) fn adopt_kept(&mut self, written: &[String]) -> Result<()> {
        self.adopt_with(None, written)
    }

    fn adopt_with(&mut self, project: Option<Project>, written: &[String]) -> Result<()> {
        // Watched, only the files written are stamped: anything else that
        // changed meanwhile is named by its events at the next request.
        let outside = reads_outside(&self.project.manifest)
            || project.as_ref().is_some_and(|p| reads_outside(&p.manifest));
        let changes = self.fresh.adopt::<crate::Eda>(written, outside)?;
        if changes.iter().all(|(p, _)| written.contains(p)) {
            if let Some(project) = project {
                self.set_project(project);
            }
        } else {
            let loaded = load(&self.root, self.fresh.stamps(), &*self.pins);
            let project = self.fresh.loaded(loaded, &changes)?;
            self.set_project(project);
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
        let mut files = Files::clone(&self.fresh.stamps().snapshot());
        // In a dry run (every write is one until kept, ryueda 15.A) the
        // files are as its writes left them, so a request reading them
        // after its own commit reads what it wrote.
        if let Some(Some(d)) = &self.dry {
            for (path, bytes) in &d.writes {
                match bytes {
                    Some(b) => {
                        files.insert(path.clone(), b.clone());
                    }
                    None => {
                        files.remove(path);
                    }
                }
            }
        }
        files
    }

    /// [`Self::snapshot`], shared: a pointer, where the caller only reads
    /// it (a write's files before and after, for the activity log).
    pub fn files(&self) -> std::sync::Arc<Files> {
        self.fresh.stamps().snapshot()
    }
}

/// The most bytes a board's state and its kept state before may hold
/// together (design 1036's `live_keep_bytes`; a constant in 8.B).
pub const LIVE_KEEP_BYTES: usize = 256 << 20;

/// Drops board states on a thread of their own, off the request's path.
/// Nothing reads them again, so when they go changes no answer.
fn drop_later(states: Vec<(crate::id::Id, String, crate::board::live::Live)>) {
    if !states.is_empty() {
        std::thread::spawn(move || drop(states));
    }
}

/// [`Session::board_key`] of board `board` in project `p`; `None` when
/// it has no such board.
fn board_key_of(p: &Project, board: &crate::id::Id) -> Option<String> {
    let b = p.boards.get(board)?;
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.board-shapes.1");
    crate::design::piece(&mut h, board.as_str().as_bytes());
    // The board's files but its documents (ryueda 20.E): a document's
    // write leaves its check, shapes and owners kept.
    h.update(&crate::board::load::digest_without_documents(b));
    for (k, v) in crate::server::revisions(p) {
        if k == "project" || k.starts_with("lib/") || k.starts_with("block/") {
            crate::design::piece(&mut h, k.as_bytes());
            crate::design::piece(&mut h, v.to_string().as_bytes());
        }
    }
    // The organisation's board lint (ryueda 16.I), which no revision above
    // covers: what of it changes the check.
    let org = crate::board::lint::Lints::under(p, Default::default()).key();
    if !org.is_empty() {
        crate::design::piece(&mut h, org.as_bytes());
    }
    Some(h.finalize().to_hex().to_string())
}

/// A dry run's writes: each path's bytes, or `None` to delete it.
pub(crate) type DryWrites = Vec<(String, Option<std::sync::Arc<[u8]>>)>;

/// Each board a dry run put aside, with its findings before it.
pub(crate) type DryBoards<'a> = Vec<(&'a crate::id::Id, &'a crate::board::drc::Found)>;

/// What a dry run put aside: the project before it, each touched board's
/// check before it, and each board state an update in it replaced (a
/// rebuild's, a swap's).
pub(crate) struct Dry {
    project: Project,
    lives: Vec<(crate::id::Id, String, crate::board::live::Live)>,
    /// Each touched board's check before the dry run (ryueda 15.A's
    /// `checks`), the kept state's findings, by pointer.
    checks: Vec<(crate::id::Id, crate::board::drc::Found)>,
    /// Every touched board the session held no state for before the dry
    /// run: [`Session::end_dry`] leaves none for it.
    unheld: std::collections::BTreeSet<String>,
    /// The writes the dry run judged, in order: each path's bytes, or
    /// `None` to delete it (model files too, ryueda 15.A).
    writes: Vec<(String, Option<std::sync::Arc<[u8]>>)>,
    /// The session's states before, as the dry run found them.
    befores: Vec<(crate::id::Id, String, crate::board::live::Live)>,
    /// Boards only documents were written under: their state is kept,
    /// not put aside, and is theirs before as after (ryueda 20.E).
    same: Vec<crate::id::Id>,
    /// Each of `checks`' boards' lint before the dry run (ryueda 16.H).
    lints: Vec<(crate::id::Id, crate::board::lint::Sums)>,
}

/// The boards of `now` not already in `same`.
fn same_new(same: &[crate::id::Id], now: Vec<crate::id::Id>) -> Vec<crate::id::Id> {
    now.into_iter().filter(|b| !same.contains(b)).collect()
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

/// The codes of the findings only one of two checks has, and what those
/// findings name: the first twenty.
fn differing(
    a: &crate::board::drc::BoardCheck,
    b: &crate::board::drc::BoardCheck,
) -> (Vec<String>, Vec<String>) {
    use std::collections::BTreeSet;
    let all = |c: &crate::board::drc::BoardCheck| -> BTreeSet<String> {
        (c.findings.iter().chain(c.lint.iter().map(|f| &**f)))
            .map(|f| serde_json::to_string(f).unwrap_or_default())
            .collect()
    };
    let (a, b) = (all(a), all(b));
    let (mut codes, mut refs) = (BTreeSet::new(), BTreeSet::new());
    for f in a.symmetric_difference(&b) {
        let v: serde_json::Value = serde_json::from_str(f).unwrap_or_default();
        codes.extend(v["code"].as_str().map(str::to_owned));
        let named = v["refs"].as_array().into_iter().flatten();
        refs.extend(named.filter_map(|r| r.as_str().map(str::to_owned)));
    }
    (
        codes.into_iter().collect(),
        refs.into_iter().take(20).collect(),
    )
}

#[cfg(test)]
mod tests {
    /// ryueda 27.A: what writes files checks from scratch: with a kept
    /// check that lost its findings, each says what a new session says, and
    /// warns once that the kept one was wrong. An ordinary export doesn't.
    #[test]
    fn exports_check_from_scratch_and_say_when_the_kept_check_was_wrong() {
        use serde_json::json;
        let (_d, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let ask = |s: &mut super::Session, method: &str, params: serde_json::Value| {
            let call = crate::proto::Call::from_rpc(method, Some(params)).unwrap();
            crate::server::answer(s, None, None, call, &Default::default())
                .map(|a| (a.result, a.binary))
                .unwrap()
        };
        let made = ask(
            &mut s,
            "board.document.create",
            json!({"board": "b", "type": "fabrication", "id": "fab"}),
        );
        assert!(made.0["document"].is_string(), "{}", made.0);
        let b = crate::id::Id::parse("b", "board").unwrap();
        for (method, params) in [
            ("board.export", json!({"board": "b", "allow_errors": true})),
            ("board.mcad", json!({"board": "b"})),
            (
                "board.document.export",
                json!({"board": "b", "document": "fab", "format": "svg"}),
            ),
        ] {
            let mut new = super::Session::open(s.root()).unwrap();
            let want = ask(&mut new, method, params.clone());
            assert!(want.0.get("warnings").is_none(), "{method}: {}", want.0);
            assert_eq!(ask(&mut s, method, params.clone()), want, "{method}");
            s.board_check(&b).unwrap();
            s.lives[0].2.lose_findings();
            let mut got = ask(&mut s, method, params.clone());
            let said = got.0.as_object_mut().unwrap().remove("warnings").unwrap();
            assert_eq!(said.as_array().unwrap().len(), 1, "{method}: {said}");
            assert_eq!(said[0]["code"], "kept_check_differed");
            assert!(!said[0]["codes"].as_array().unwrap().is_empty(), "{said}");
            assert_eq!(got, want, "{method}");
            // The one from scratch is kept now.
            assert_eq!(ask(&mut s, method, params), want, "{method} again");
        }
    }

    /// ryueda 27.A: with `RYUEDA_CHECK_KEPT` a kept check that lost its
    /// findings panics; without it, it answers.
    #[test]
    fn a_kept_check_can_be_held_to_a_fresh_one() {
        let (_d, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse("b", "board").unwrap();
        s.check_kept = false;
        assert!(!s.board_check(&b).unwrap().findings.is_empty());
        s.lives[0].2.lose_findings();
        assert!(s.board_check(&b).unwrap().findings.is_empty());
        s.check_kept = true;
        let held =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.board_check(&b).map(drop)));
        let said = *held.unwrap_err().downcast::<String>().unwrap();
        assert!(said.contains(super::CHECK_KEPT), "{said}");
    }

    /// ryueda 20.E: a dry write under `boards/<b>/documents/` leaves the
    /// board's state where it is, named for `checks` but not touched; one
    /// anywhere else under `boards/<b>/` still touches it: its findings
    /// before are kept, and its check is edited in place (ryueda 21.C).
    #[test]
    fn only_a_documents_write_leaves_the_board_unforked() {
        let (dir, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse("b", "board").unwrap();
        let before = s.board_check(&b).unwrap();
        let via = std::fs::read(dir.path().join("board/boards/b/vias/v1.json")).unwrap();
        let mut moved: serde_json::Value = serde_json::from_slice(&via).unwrap();
        moved["at"][0] = serde_json::json!(moved["at"][0].as_i64().unwrap() + 1_000_000);
        let doc = crate::canonical::to_string(&serde_json::json!({
            "format": 1, "kind": "ryueda.board-document", "type": "custom",
            "name": "Notes", "sheets": {"s1": {"size": "iso_a4"}},
        }));
        for (path, bytes, forked) in [
            ("boards/b/documents/notes.json", doc, false),
            (
                "boards/b/vias/v1.json",
                crate::canonical::to_string(&moved),
                true,
            ),
        ] {
            s.begin_dry();
            let mut w = crate::write::Writes::default();
            w.0.push((path.into(), Some(bytes)));
            crate::write::commit(&mut s, "w", w).unwrap();
            let aside = s.dry_before().unwrap().1.iter().any(|(i, _)| **i == b);
            assert_eq!(aside, forked, "{path}: put aside");
            assert_eq!(s.dry_same().contains(&b), !forked, "{path}: kept");
            let deltas = crate::checks::boards(&mut s);
            assert_eq!(deltas.len(), 1, "{path}: the board is reported");
            let ids = |f: &[crate::board::drc::Finding]| -> Vec<String> {
                f.iter().map(|f| f.id.clone()).collect()
            };
            assert_eq!(
                deltas[0]
                    .before
                    .iter()
                    .map(|f| f.id.clone())
                    .collect::<Vec<_>>(),
                ids(&before.findings),
                "{path}: its findings before"
            );
            let now = s.board_check(&b).unwrap();
            assert_eq!(std::sync::Arc::ptr_eq(&before, &now), !forked, "{path}");
            s.end_dry();
            // A documents write never touched the state, so its check is
            // the very one before; an edit in place (ryueda 21.C) is
            // carried back by the next check, which finds what it did.
            let back = s.board_check(&b).unwrap();
            if !forked {
                assert!(std::sync::Arc::ptr_eq(&before, &back), "{path}: kept");
            }
            assert_eq!(ids(&back.findings), ids(&before.findings), "{path}: back");
        }
    }

    /// ryueda 20.E on 21.C's kept checks: a documents write and then a
    /// via's in one dry run report the board once, from the check the
    /// via's write kept, not as one only documents were written under.
    #[test]
    fn a_documents_write_then_a_vias_reports_the_board_from_its_kept_check() {
        let (dir, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse("b", "board").unwrap();
        let before = s.board_check(&b).unwrap();
        let via = std::fs::read(dir.path().join("board/boards/b/vias/v1.json")).unwrap();
        let mut moved: serde_json::Value = serde_json::from_slice(&via).unwrap();
        moved["at"][0] = serde_json::json!(moved["at"][0].as_i64().unwrap() + 1_000_000);
        let doc = crate::canonical::to_string(&serde_json::json!({
            "format": 1, "kind": "ryueda.board-document", "type": "custom",
            "name": "Notes", "sheets": {"s1": {"size": "iso_a4"}},
        }));
        s.begin_dry();
        for (path, bytes) in [
            ("boards/b/documents/notes.json", doc),
            ("boards/b/vias/v1.json", crate::canonical::to_string(&moved)),
        ] {
            let mut w = crate::write::Writes::default();
            w.0.push((path.into(), Some(bytes)));
            crate::write::commit(&mut s, "w", w).unwrap();
        }
        assert!(!s.dry_same().contains(&b), "touched by the via's write");
        let deltas = crate::checks::boards(&mut s);
        assert_eq!(deltas.len(), 1, "the board once");
        let ids = |f: &[crate::board::drc::Finding]| -> Vec<String> {
            f.iter().map(|f| f.id.clone()).collect()
        };
        assert_eq!(
            deltas[0]
                .before
                .iter()
                .map(|f| f.id.clone())
                .collect::<Vec<_>>(),
            ids(&before.findings)
        );
        s.end_dry();
    }

    /// ryueda 15.A: a dry write that moves a board's key (the project's
    /// revision) puts the board aside: its findings before are known, and
    /// the dry run leaves its state and the undo states as they were.
    #[test]
    fn a_dry_write_leaves_each_boards_state() {
        let (_d, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse("b", "board").unwrap();
        let ids = |s: &mut super::Session| -> Vec<String> {
            s.board_check(&b)
                .unwrap()
                .findings
                .iter()
                .map(|f| f.id.clone())
                .collect()
        };
        let before = ids(&mut s);
        let befores = s.befores.len();
        s.begin_dry();
        let mut w = crate::write::Writes::default();
        w.0.push((
            "erc.json".into(),
            Some(crate::validate::tests::erc("warning")),
        ));
        crate::write::commit(&mut s, "erc", w).unwrap();
        assert!(
            s.dry_before().unwrap().1.iter().any(|(i, _)| **i == b),
            "the board is put aside"
        );
        let _ = ids(&mut s);
        s.end_dry();
        assert_eq!(s.befores.len(), befores, "a dry run takes no undo slot");
        assert_eq!(ids(&mut s), before);
    }

    /// #2661: while the manifest is cut short every check is refused, not
    /// the first alone, and what changed is told once it reads again. So
    /// for what a write's own check couldn't load.
    #[test]
    fn a_manifest_cut_short_is_refused_until_it_reads() {
        let (dir, _) = crate::netlist::tests::project(&[]);
        let root = dir.path().join("board");
        let mut s = Session::open(&root).unwrap();
        let (manifest, attributes) = (root.join(MANIFEST), root.join(".gitattributes"));
        let whole = std::fs::read_to_string(&manifest).unwrap();
        for by_write in [false, true] {
            std::fs::write(&manifest, &whole[..whole.len() / 2]).unwrap();
            std::fs::write(&attributes, format!("# outside {by_write}\n")).unwrap();
            if by_write {
                let e = s.adopt_kept(&[".gitattributes".to_owned()]).unwrap_err();
                assert_eq!(e.code, Code::InvalidJson, "{e}");
            }
            for _ in 0..3 {
                let e = s.refresh_changes().unwrap_err();
                assert_eq!(e.code, Code::InvalidJson, "{e}");
            }
            std::fs::write(&manifest, &whole).unwrap();
            let changed = s.refresh_changes().unwrap();
            assert!(
                changed.iter().any(|(p, _)| p == ".gitattributes"),
                "{changed:?}"
            );
            assert!(s.refresh_changes().unwrap().is_empty());
        }
    }

    /// A watched session (ryueda 7.E) sees what changed on disk from its
    /// file events, and takes in its own writes, as a session checking
    /// every file does.
    #[test]
    fn a_watched_session_sees_outside_edits_and_its_own_writes() {
        eprintln!("#1778: project");
        let (dir, _) = crate::netlist::tests::project(&[]);
        let root = dir.path().join("board");
        let marks = tempfile::tempdir().unwrap();
        eprintln!("#1778: open");
        let mut s = Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m"));
        eprintln!("#1778: watch status");
        assert_eq!(s.watch_status().unwrap()["watching"], true);
        // The first request checks every file: the watch just started.
        eprintln!("#1778: first refresh");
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
        eprintln!("#1778: outside write");
        std::fs::write(&rail, crate::canonical::to_string(&v)).unwrap();
        eprintln!("#1778: refresh after it");
        let changes = s.refresh_changes().unwrap();
        assert_eq!(changes, vec![(rel.clone(), "modified")]);
        eprintln!("#1778: refresh again");
        assert!(s.refresh_changes().unwrap().is_empty(), "nothing more");
        // A write of its own, taken in: the next request finds nothing new.
        let w = crate::write::Writes(vec![(rel.clone(), Some(text.clone()))]);
        eprintln!("#1778: commit");
        crate::write::commit(&mut s, "a rail", w).unwrap();
        eprintln!("#1778: refresh after commit");
        assert!(s.refresh_changes().unwrap().is_empty(), "its own write");
        assert_eq!(std::fs::read_to_string(&rail).unwrap(), text);
        eprintln!("#1778: status");
        let w = s.watch_status().unwrap();
        assert_eq!(w["full_checks"], 1, "{w}");
        assert!(w["narrowed_checks"].as_u64().unwrap() >= 3, "{w}");
        assert_eq!(
            ryu_session::fresh::no_watch_var(<crate::Eda as ryu_session::Product>::NAME),
            "RYUEDA_NO_WATCH"
        );
        eprintln!("#1778: drop");
        drop(s);
        eprintln!("#1778: end");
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
    fn a_boards_flattened_shapes_are_kept_and_pruned() {
        use crate::board::shapes::tests as fx;
        let (dir, mut s) = fx::session_with_via_in_pour();
        let b = crate::id::Id::parse(fx::BOARD, "board").unwrap();
        let a = s.board_scene_owners(&b).unwrap();
        let kept = s.flattened_len(&b);
        assert!(kept > 0);
        let again = s.board_scene_owners(&b).unwrap();
        assert_eq!(a, again);
        assert_eq!(s.flattened_len(&b), kept, "nothing new flattened");
        fx::move_via(dir.path(), 1_000_000);
        // As the daemon does before every request.
        s.refresh_changes().unwrap();
        let moved = s.board_scene_owners(&b).unwrap();
        assert_ne!(a, moved);
        // What is kept is what a scene from nothing keeps, and the scene
        // is that scene, over and over.
        let mut dx = 1_000_000;
        for _ in 0..4 {
            let mut new = Session::open(s.root()).unwrap();
            assert_eq!(
                new.board_scene_owners(&b).unwrap(),
                s.board_scene_owners(&b).unwrap()
            );
            assert_eq!(s.flattened_len(&b), new.flattened_len(&b), "pruned");
            dx = -dx;
            fx::move_via(dir.path(), dx);
            s.refresh_changes().unwrap();
        }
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
            None,
            Some("b"),
            None,
        )
        .unwrap();
        let id = crate::id::Id::parse("b", "board").unwrap();
        let a = s.board_check(&id).unwrap();
        let b = s.board_check(&id).unwrap();
        assert!(std::sync::Arc::ptr_eq(&a, &b), "kept");
        crate::board::cmd::edit(&mut s, "b", Some("C"), None, None, None, None, None, None)
            .unwrap();
        // --layers and --stackup together (the protocol allows it; the
        // CLI's flags conflict) are refused, not one quietly winning.
        let both = serde_json::json!({"layers": []});
        let e = crate::board::cmd::edit(
            &mut s,
            "b",
            None,
            None,
            None,
            Some(4),
            Some(&both),
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidParam);
        let c = s.board_check(&id).unwrap();
        assert!(
            !std::sync::Arc::ptr_eq(&a, &c),
            "built again after the board moved"
        );
    }

    #[test]
    fn an_undo_back_to_the_state_before_a_rebuild_takes_it_back() {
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
            None,
            Some("b"),
            None,
        )
        .unwrap();
        let id = crate::id::Id::parse("b", "board").unwrap();
        let first = std::sync::Arc::as_ptr(&s.board_check(&id).unwrap());
        let file = root.join("boards/b/board.json");
        let original = std::fs::read(&file).unwrap();
        // The board file changed: a rebuild, and the state before kept.
        crate::board::cmd::edit(&mut s, "b", Some("C"), None, None, None, None, None, None)
            .unwrap();
        let changed = std::sync::Arc::as_ptr(&s.board_check(&id).unwrap());
        assert_ne!(first, changed);
        assert_eq!(s.befores.len(), 1);
        let edited = std::fs::read(&file).unwrap();
        // Undone (the file put back): the very state before, no rebuild.
        std::fs::write(&file, &original).unwrap();
        s.reload().unwrap();
        let back = std::sync::Arc::as_ptr(&s.board_check(&id).unwrap());
        assert_eq!(first, back, "taken back, not rebuilt");
        // And redone: the changed state comes back the same way.
        std::fs::write(&file, &edited).unwrap();
        s.reload().unwrap();
        assert_eq!(
            changed,
            std::sync::Arc::as_ptr(&s.board_check(&id).unwrap())
        );
    }

    /// ryueda 23.E: a fork carried to a proposed project judges it as a
    /// fresh check would, and leaves the kept check as it was.
    #[test]
    fn a_fork_leaves_the_kept_check_as_it_was() {
        let (_d, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse("b", "board").unwrap();
        let kept = std::sync::Arc::as_ptr(&s.board_check(&b).unwrap());
        let path = "boards/b/vias/v1.json";
        let mut v: serde_json::Value = serde_json::from_slice(&s.files()[path]).unwrap();
        v["at"][0] = serde_json::json!(v["at"][0].as_i64().unwrap() + 2_000_000);
        let mut w = crate::write::Writes::default();
        w.0.push((path.into(), Some(crate::canonical::to_string(&v))));
        let view = crate::write::proposed_with(&s, &w, &[]).unwrap();
        let fresh = crate::board::drc::FRESH.with(|c| c.get());
        let mut f = s.board_fork(&b).unwrap();
        f.update(&view, &view.boards[&b]).unwrap();
        assert_eq!(crate::board::drc::FRESH.with(|c| c.get()), fresh);
        let whole = crate::board::drc::check(&view, &view.boards[&b]).unwrap();
        let ids = |c: &crate::board::drc::BoardCheck| -> Vec<String> {
            c.findings.iter().map(|f| f.id.clone()).collect()
        };
        assert_eq!(ids(f.check()), ids(&whole));
        assert_eq!(
            serde_json::to_value(&f.check().findings).unwrap(),
            serde_json::to_value(&whole.findings).unwrap()
        );
        let checks = s.board_checks;
        assert_eq!(std::sync::Arc::as_ptr(&s.board_check(&b).unwrap()), kept);
        assert_eq!(s.board_checks, checks + 1);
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
            "review/r1.json",
            "review/checklists/power.json",
            "comments/c1.json",
            // Not listed.
            "README.md",
            "designs/x/d.json",
            "releases/d.json",
            "library/a/b/c.json",
            "boards/b/a/b/c.json",
            "review/notes/x.json",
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
            "review/notes/x.json",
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

    #[test]
    fn a_board_at_a_revision_is_checked_once_and_kept() {
        let (_d, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let id = s.project().boards.keys().next().unwrap().clone();
        let then = std::sync::Arc::new(s.project().clone());
        let a = s
            .board_at("k1", &then, &id)
            .unwrap()
            .expect("the revision has the board");
        let b = s.board_at("k1", &then, &id).unwrap().unwrap();
        assert!(std::sync::Arc::ptr_eq(&a, &b), "kept by its revision's key");
        assert!(!a.owners.is_empty());
        let c = s.board_at("k2", &then, &id).unwrap().unwrap();
        assert!(!std::sync::Arc::ptr_eq(&a, &c));
        let gone = crate::id::Id::parse("nosuchboard", "board").unwrap();
        assert!(s.board_at("k1", &then, &gone).unwrap().is_none());
    }
}
