//! Diagnosing and repairing a project folder. A folder can break in ways a
//! single file can't: a lost manifest, a feature file nobody lists, Git
//! conflict markers, a sync tool's conflicted copy. `doctor` reports each
//! with a stable code, and never changes anything itself.
//!
//! It reads the folder directly, not through [`crate::doc::project`], so
//! it works on a project that can't be opened. Only a sketch that reads
//! other features is judged by loading the project and rebuilding its
//! part, when the project loads.

use crate::doc::canonical;
use crate::doc::files::{Feature, Manifest, ParametersFile, PartFile, PartKind};
use crate::doc::id::Id;
use crate::doc::id::ProjectId;
use crate::doc::lock::CadLock;
use crate::doc::project::{IMPORTS, MANIFEST, PDM_CONFIG, Project, write_atomic};
use crate::doc::source::Folder;
use crate::error::{Code, Error, Result};
use crate::expr::Env;
use crate::git::Repo;
use crate::rebuild::PartResult;
use crate::session::Session;
use crate::units::Unit;
use ryu_session::job::{Job, Phase};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// One problem, as reported.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// A stable code: see [`CODES`].
    pub code: &'static str,
    /// `error` (the project or a part can't be used as it is) or `warning`.
    pub severity: &'static str,
    /// The files involved, relative to the root.
    pub files: Vec<String>,
    pub message: String,
    /// Fields its report has besides these (`parameter_unused`'s `part`
    /// or `scope` and `parameters`); most issues have none.
    pub details: Map<String, Value>,
}

impl Issue {
    pub fn to_json(&self) -> Value {
        let mut v = json!({"code": self.code, "severity": self.severity, "files": self.files,
                           "message": self.message});
        for (k, x) in &self.details {
            v[k] = x.clone();
        }
        v
    }

    /// The issue with `key` among its details.
    pub fn with(mut self, key: &str, value: Value) -> Issue {
        self.details.insert(key.to_owned(), value);
        self
    }
}

/// Every issue code, each with its severity.
pub const CODES: [(&str, &str); 52] = [
    ("missing_manifest", "error"),
    ("missing_part_index", "error"),
    ("listed_feature_missing", "error"),
    ("orphan_feature", "warning"),
    ("invalid_json", "error"),
    ("invalid_document", "error"),
    ("conflict_markers", "error"),
    ("sync_conflict_copy", "warning"),
    ("invalid_file_name", "warning"),
    ("case_collision", "error"),
    ("unknown_file", "warning"),
    ("non_canonical", "warning"),
    ("format_too_new", "error"),
    ("cloud_sync_folder", "warning"),
    ("sketch_stale", "warning"),
    ("assembly_stale", "warning"),
    ("insert_behind", "warning"),
    ("not_found", "error"),
    ("gitattributes_missing", "warning"),
    ("git_drivers_missing", "warning"),
    ("merge_conflict", "error"),
    ("git_hook_missing", "warning"),
    ("git_hook_foreign", "warning"),
    ("property_unknown", "error"),
    ("property_invalid", "error"),
    ("part_number_invalid", "error"),
    ("part_number_duplicate", "error"),
    ("project_id_missing", "warning"),
    ("import_file_missing", "error"),
    ("import_file_changed", "error"),
    ("import_unused", "warning"),
    ("import_large", "warning"),
    ("import_misplaced", "warning"),
    ("font_file_missing", "error"),
    ("font_file_changed", "error"),
    ("font_unused", "warning"),
    ("font_untracked", "warning"),
    ("bom_item_missing", "warning"),
    ("bom_item_duplicate", "error"),
    ("bom_item_unused", "warning"),
    ("material_unknown", "warning"),
    ("appearance_unresolved", "warning"),
    ("explode_unresolved", "warning"),
    ("motion_unresolved", "warning"),
    ("reference_followed", "warning"),
    ("parameter_shadows", "error"),
    ("parameter_unused", "warning"),
    ("dependency_invalid", "error"),
    ("project_id_duplicate", "error"),
    ("lock_invalid", "error"),
    ("dependency_unlocked", "error"),
    ("lock_unused", "warning"),
];

/// Doctor's codes for the dependencies and the lock: `check` reports them
/// itself, with `source: deps`, so it leaves out doctor's copies.
pub const DEPS_CODES: [&str; 5] = [
    "dependency_invalid",
    "project_id_duplicate",
    "lock_invalid",
    "dependency_unlocked",
    "lock_unused",
];

/// The size past which an imported file is `import_large`: Git keeps
/// every version of it whole.
pub const LARGE_IMPORT: u64 = 100 * 1024 * 1024;

fn issue(code: &'static str, files: Vec<String>, message: String) -> Issue {
    let severity = CODES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, s)| *s)
        .expect("a known code");
    Issue {
        code,
        severity,
        files,
        message,
        details: Map::new(),
    }
}

/// What a file holds, as far as doctor is concerned.
enum Read {
    Missing,
    /// It parsed: the value, and whether it was canonical.
    Json(Value, bool),
    /// It didn't; the issue says why.
    Bad(Issue),
}

/// Whether a file holds Git conflict markers.
fn has_markers(text: &str) -> bool {
    let line = |p: &str| text.lines().any(|l| l.starts_with(p));
    line("<<<<<<< ") && line(">>>>>>> ")
}

fn read(root: &Path, rel: &str) -> Read {
    let path = root.join(rel);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(_) if !path.exists() => return Read::Missing,
        Err(e) => {
            return Read::Bad(issue(
                "unknown_file",
                vec![rel.to_owned()],
                format!("{rel} can't be read: {e}"),
            ));
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Read::Bad(issue(
            "invalid_json",
            vec![rel.to_owned()],
            format!("{rel} is not UTF-8"),
        ));
    };
    if has_markers(&text) {
        return Read::Bad(issue(
            "conflict_markers",
            vec![rel.to_owned()],
            format!(
                "{rel} has Git conflict markers: a merge is unfinished; resolve it, then commit"
            ),
        ));
    }
    match canonical::parse(&text) {
        Ok(v) if crate::doc::project::conflicted(&v, rel).is_some() => Read::Bad(issue(
            "merge_conflict",
            vec![rel.to_owned()],
            format!(
                "{rel} has unresolved merge conflicts: see `ryucad merge status`, then `ryucad merge resolve`"
            ),
        )),
        Ok(v) => Read::Json(v, canonical::is_canonical(&text)),
        Err(e) => Read::Bad(issue(
            "invalid_json",
            vec![rel.to_owned()],
            format!("{rel}: {}", e.message),
        )),
    }
}

/// The issue for a document that parsed but doesn't hold what it should.
fn document_issue(rel: &str, e: &crate::error::Error) -> Issue {
    let code = if e.code == Code::FormatTooNew {
        "format_too_new"
    } else {
        "invalid_document"
    };
    issue(code, vec![rel.to_owned()], format!("{rel}: {}", e.message))
}

/// The names in a folder, sorted; empty when it doesn't exist.
fn names(dir: &Path) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = fs::read_dir(dir)
        .map(|it| {
            it.flatten()
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        e.path().is_dir(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// If `name` (without `.json`) looks like a sync tool's copy of one of
/// `originals`, the original: `boss (1)`, `boss (Dana's conflicted copy
/// 2026-10-16)`, `boss - Copy`, `boss copy 2`, `boss-DESKTOP-1A2B`.
pub fn copy_of<'a>(stem: &str, originals: &[&'a str]) -> Option<&'a str> {
    let mut best: Option<&str> = None;
    for o in originals {
        let Some(rest) = stem.strip_prefix(*o) else {
            continue;
        };
        let paren = rest.starts_with(" (") && rest.ends_with(')');
        let windows = rest == " - Copy"
            || rest.strip_prefix(" - Copy (").is_some_and(|r| {
                r.strip_suffix(')')
                    .is_some_and(|n| n.parse::<u32>().is_ok())
            });
        let mac = rest == " copy"
            || rest
                .strip_prefix(" copy ")
                .is_some_and(|n| n.parse::<u32>().is_ok());
        let host = rest.strip_prefix('-').is_some_and(|h| {
            !h.is_empty()
                && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && h.chars().any(|c| c.is_ascii_uppercase())
        });
        if (paren || windows || mac || host) && best.is_none_or(|b| o.len() > b.len()) {
            best = Some(o);
        }
    }
    best
}

/// Where a cloud sync tool might be managing the folder.
fn cloud_folder(root: &Path) -> Option<String> {
    root.components().find_map(|c| {
        let name = c.as_os_str().to_string_lossy();
        let lower = name.to_lowercase();
        let synced = lower.starts_with("onedrive")
            || lower == "dropbox"
            || lower == "icloud drive"
            || lower == "mobile documents"
            || lower == "google drive"
            || lower == "googledrive"
            || lower == "my drive";
        synced.then(|| name.into_owned())
    })
}

/// Sorts names in a folder into the expected ones, sync copies, case
/// collisions, bad names and unknown files. `expected` decides what
/// belongs; `originals` are the names copies may be of.
fn classify(
    root: &Path,
    dir: &str,
    entries: &[(String, bool)],
    expected: impl Fn(&str, bool) -> bool,
    originals: &[&str],
    issues: &mut Vec<Issue>,
) {
    let rel = |n: &str| {
        if dir.is_empty() {
            n.to_owned()
        } else {
            format!("{dir}/{n}")
        }
    };
    let lower: BTreeMap<String, Vec<&str>> =
        entries.iter().fold(BTreeMap::new(), |mut m, (n, _)| {
            m.entry(n.to_lowercase())
                .or_insert_with(Vec::new)
                .push(n.as_str());
            m
        });
    for (name, is_dir) in entries {
        if expected(name, *is_dir) {
            continue;
        }
        let stem = name.strip_suffix(".json");
        if let Some(o) = stem.and_then(|s| copy_of(s, originals)).filter(|_| !is_dir) {
            issues.push(issue(
                "sync_conflict_copy",
                vec![rel(name), rel(&format!("{o}.json"))],
                format!(
                    "{} looks like a sync tool's copy of {}",
                    rel(name),
                    rel(&format!("{o}.json"))
                ),
            ));
            continue;
        }
        let same = &lower[&name.to_lowercase()];
        if same.len() > 1 {
            // Reported once, by the first of the colliding names.
            if same[0] == name {
                issues.push(issue(
                    "case_collision",
                    same.iter().map(|n| rel(n)).collect(),
                    format!(
                        "{} differ only in case and collide on macOS and Windows",
                        same.iter()
                            .map(|n| rel(n))
                            .collect::<Vec<_>>()
                            .join(" and ")
                    ),
                ));
            }
            continue;
        }
        let id_like = stem.unwrap_or(name);
        let looks_like_ours = if *is_dir {
            dir == "parts"
        } else {
            stem.is_some() && dir.ends_with("/features")
        };
        if looks_like_ours && Id::parse(id_like, "file").is_err() {
            issues.push(issue(
                "invalid_file_name",
                vec![rel(name)],
                format!(
                    "{} isn't a valid ID (renamed by hand?); IDs are 1 to 63 of a-z, 0-9, _ and -. Renaming changes every stable name, so it is left to you",
                    rel(name)
                ),
            ));
            continue;
        }
        let _ = root;
        issues.push(issue(
            "unknown_file",
            vec![rel(name)],
            format!("{} isn't part of a ryucad project", rel(name)),
        ));
    }
}

/// Where doctor's rebuilds come from: the daemon's session, which is
/// current and keeps its results, else a session opened on the folder the
/// first time one is needed and shared by every check after (issue #125:
/// a daemon's doctor rebuilt each assembly cold, blocking the session).
pub(crate) struct Builds<'a> {
    root: &'a Path,
    live: Option<&'a mut Session>,
    /// The daemon's session, reached for one look at a time ([`aside`]).
    shared: Option<&'a ryu_session::Reach<'a, Session>>,
    /// The state of the project `shared`'s looks began at, and whether a
    /// look has found another: what this diagnosis says then counts for
    /// nothing.
    seen: (u64, u64, u64),
    moved: bool,
    opened: Option<Option<Session>>,
    /// The dependency cache a session opened here reads, when not the
    /// machine's.
    deps: Option<ryupdm::deps::Cache>,
    /// The request's job, for a session opened here.
    job: Job,
    /// How many parts' rebuilds were asked for.
    built: usize,
    /// The parts asked about, when not every one: no other is rebuilt
    /// (#2452), so what only its rebuild says isn't said.
    only: Option<Vec<Id>>,
}

impl<'a> Builds<'a> {
    /// Rebuilds from a session opened on `root` when one is needed.
    pub(crate) fn cold(root: &'a Path) -> Self {
        Self {
            root,
            live: None,
            shared: None,
            seen: (0, 0, 0),
            moved: false,
            opened: None,
            deps: None,
            job: Job::default(),
            built: 0,
            only: None,
        }
    }

    /// The request's job: the live session's, else the one given.
    fn job(&self) -> Job {
        match &self.live {
            Some(s) => s.job().clone(),
            None => self.job.clone(),
        }
    }

    /// The same, a session opened here reading `deps` (a daemon's own
    /// dependency cache) rather than the machine's.
    pub(crate) fn reading(mut self, deps: Option<ryupdm::deps::Cache>) -> Self {
        self.deps = deps;
        self
    }

    /// Rebuilds from `session`, whose files must be current.
    pub(crate) fn live(root: &'a Path, session: &'a mut Session) -> Self {
        Self {
            root,
            live: Some(session),
            shared: None,
            seen: (0, 0, 0),
            moved: false,
            opened: None,
            deps: None,
            job: Job::default(),
            built: 0,
            only: None,
        }
    }

    /// What `look` finds in the session; `None` when the project doesn't
    /// load, or has changed since a shared session's first look. Other
    /// requests are answered between two looks at a shared session, so a
    /// look is one part's, or one short question.
    fn with<R>(&mut self, look: impl FnOnce(&mut Session) -> R) -> Option<R> {
        if let Some(s) = self.live.as_deref_mut() {
            return Some(look(s));
        }
        if let Some(reach) = self.shared {
            if self.moved {
                return None;
            }
            let (mut look, mut found) = (Some(look), None);
            reach(false, &mut |slot| {
                let Some(s) = slot.as_mut().filter(|s| s.mark() == self.seen) else {
                    return;
                };
                let Some(look) = look.take() else { return };
                s.set_job(self.job.clone());
                found = Some(look(s));
                s.set_job(Job::default());
            });
            self.moved = found.is_none();
            return found;
        }
        let (root, deps, job) = (self.root, self.deps.clone(), &self.job);
        self.opened
            .get_or_insert_with(|| {
                let mut s = Session::open(root).ok()?;
                if let Some(d) = deps {
                    s.set_deps_cache(d);
                }
                s.set_job(job.clone());
                Some(s)
            })
            .as_mut()
            .map(look)
    }

    /// Whether a shared session's project has changed since its first
    /// look, so that nothing more need be asked.
    fn stale(&mut self) -> bool {
        self.shared.is_some() && self.with(|_| ()).is_none()
    }

    /// Whether `part` is one of those asked about.
    fn asked(&self, part: &str) -> bool {
        match &self.only {
            Some(ids) => ids.iter().any(|id| id.as_str() == part),
            None => true,
        }
    }

    /// Part `part` as loaded and its rebuild, if the project loads.
    fn rebuilt(&mut self, part: &str) -> Option<(crate::doc::project::Part, PartResult)> {
        let id = Id::parse(part, "part").ok()?;
        // Asked of thousands of parts, their rebuilds may go as it goes.
        let trim = (self.built + 1).is_multiple_of(64);
        let found = self.with(|s| {
            let p = s.project().parts.get(&id)?.clone();
            let r = s.rebuilt(&id).ok()?.clone();
            if trim {
                s.trim();
            }
            Some((p, r))
        })?;
        self.built += usize::from(found.is_some());
        found
    }
}

/// Every issue in the project at `root`, in a fixed order.
pub fn diagnose(root: &Path) -> Vec<Issue> {
    diagnose_in(&mut Builds::cold(root))
}

/// [`diagnose`] from `session`'s own rebuilds (#2451), for its request
/// (`check`'s): each part it judges is a boundary, and a cancel stops it
/// there (the request answers `cancelled`). Given `only`, no other part is
/// rebuilt (#2452): the others' issues are what their files alone say.
pub(crate) fn diagnose_with(session: &mut Session, only: Option<&[Id]>) -> Vec<Issue> {
    let root = session.root().to_owned();
    let mut builds = Builds::live(&root, session);
    builds.only = only.map(<[Id]>::to_vec);
    diagnose_in(&mut builds)
}

/// Every issue, rebuilding through `builds`.
fn diagnose_in(builds: &mut Builds) -> Vec<Issue> {
    let root = builds.root;
    let mut issues = Vec::new();
    if let Some(name) = cloud_folder(root) {
        issues.push(issue(
            "cloud_sync_folder",
            Vec::new(),
            format!("the project is inside {name}: sync tools and Git fight over files; consider moving it"),
        ));
    }
    let mut unit = Unit::Mm;
    let mut manifest = None;
    match read(root, MANIFEST) {
        Read::Missing => issues.push(issue(
            "missing_manifest",
            vec![MANIFEST.to_owned()],
            format!("{MANIFEST} is missing"),
        )),
        Read::Bad(i) => issues.push(i),
        Read::Json(v, canonical) => match Manifest::from_json(&v) {
            Ok(m) => {
                unit = m.default_unit;
                if !canonical {
                    issues.push(non_canonical(MANIFEST));
                }
                manifest = Some(m);
            }
            Err(e) => issues.push(document_issue(MANIFEST, &e)),
        },
    }
    let root_names: Vec<(String, bool)> = names(root)
        .into_iter()
        .filter(|(n, d)| !d && n.starts_with("ryucad") && n.ends_with(".json") && n != MANIFEST)
        .collect();
    classify(
        root,
        "",
        &root_names,
        |_, _| false,
        &["ryucad"],
        &mut issues,
    );
    let parts = names(&root.join("parts"));
    let part_ids: Vec<&str> = parts
        .iter()
        .filter(|(n, d)| *d && Id::parse(n, "part").is_ok())
        .map(|(n, _)| n.as_str())
        .collect();
    classify(
        root,
        "parts",
        &parts,
        |n, d| d && Id::parse(n, "part").is_ok(),
        &[],
        &mut issues,
    );
    let project = diagnose_parameters(root, &mut issues);
    let job = builds.job();
    let stage = job.begin(Phase::Check, "parts", part_ids.len());
    for part in &part_ids {
        if stage.step(|| part.to_string()).is_err() {
            // The request answers `cancelled` (`Job::settle`).
            return issues;
        }
        diagnose_part(builds, part, unit, &project, &mut issues);
        if builds.moved {
            return issues;
        }
    }
    drop(stage);
    let asked: Vec<&str> = part_ids
        .iter()
        .copied()
        .filter(|p| builds.asked(p))
        .collect();
    diagnose_assemblies(builds, &asked, &mut issues);
    diagnose_inserts(builds, &mut issues);
    diagnose_followed(builds, &asked, &mut issues);
    // Each of these reads every part's files.
    if builds.stale() {
        return issues;
    }
    diagnose_unused(root, &mut issues);
    diagnose_items(&mut issues, root);
    if builds.stale() {
        return issues;
    }
    diagnose_imports(root, &part_ids, unit, &mut issues);
    diagnose_fonts(root, &part_ids, &mut issues);
    diagnose_annotations(root, &mut issues);
    diagnose_measures(root, &mut issues);
    if builds.stale() {
        return issues;
    }
    diagnose_templates(root, &mut issues);
    diagnose_placements(root, &mut issues);
    if builds.stale() {
        return issues;
    }
    diagnose_pdm(root, manifest.as_ref(), &part_ids, &mut issues);
    diagnose_deps(builds, manifest.as_ref(), &mut issues);
    diagnose_materials(root, &part_ids, &mut issues);
    diagnose_drawing_lint(root, &mut issues);
    diagnose_hole_standards(root, &mut issues);
    diagnose_components(root, &mut issues);
    diagnose_releases(root, &mut issues);
    diagnose_git(root, &mut issues);
    issues
}

/// The files under `imports/` and the import features that read them: a
/// name that isn't `<id>.step` or `<id>.pcba.json` is unknown (a PCBA
/// document is read by its board blank and used by its instances); a listed import whose file is
/// missing, or isn't the bytes it was written against, is an error; a
/// file no listed import reads is unused; one past [`LARGE_IMPORT`] is
/// large.
fn diagnose_imports(root: &Path, parts: &[&str], unit: Unit, issues: &mut Vec<Issue>) {
    use crate::doc::import::is_import_path;
    let entries = names(&root.join(IMPORTS));
    classify(
        root,
        IMPORTS,
        &entries,
        |n, d| !d && is_import_path(&format!("{IMPORTS}/{n}")),
        &[],
        issues,
    );
    // Each file's readers: the feature files, with the hash they name.
    let mut readers: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut placed: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for part in parts {
        let Some(list) = listed(root, part) else {
            continue;
        };
        for fid in &list.features {
            let rel = format!("parts/{part}/features/{fid}.json");
            let Read::Json(v, _) = read(root, &rel) else {
                continue;
            };
            // An import reads its file, a board blank its PCBA document;
            // an instance placing a PCBA's occurrence uses the document
            // without naming its bytes (ryueda 9.B).
            if !matches!(
                v.get("type").and_then(Value::as_str),
                Some("import" | "board_blank" | "instance")
            ) {
                continue;
            }
            match Feature::from_json(&v, unit, &Env::empty()) {
                Ok(Feature::Import(i)) => readers
                    .entry(i.file.path)
                    .or_default()
                    .push((rel, i.file.blake3)),
                Ok(Feature::BoardBlank(b)) => readers
                    .entry(b.file.path)
                    .or_default()
                    .push((rel, b.file.blake3)),
                Ok(Feature::Instance(i)) => {
                    if let Some(u) = i.pcba {
                        placed.insert(u.file);
                    }
                }
                _ => {}
            }
        }
    }
    for (path, by) in &readers {
        let features: Vec<String> = by.iter().map(|(f, _)| f.clone()).collect();
        let Ok(bytes) = fs::read(root.join(path)) else {
            issues.push(issue(
                "import_file_missing",
                [features.clone(), vec![path.clone()]].concat(),
                format!(
                    "{path} is missing, and {} import{} it: restore it from Git or import the file again",
                    features.join(", "),
                    if features.len() == 1 { "s" } else { "" }
                ),
            ));
            continue;
        };
        let now = blake3::hash(&bytes).to_hex().to_string();
        let changed: Vec<String> = by
            .iter()
            .filter(|(_, h)| *h != now)
            .map(|(f, _)| f.clone())
            .collect();
        if !changed.is_empty() {
            issues.push(issue(
                "import_file_changed",
                [changed.clone(), vec![path.clone()]].concat(),
                format!(
                    "{path} isn't the file {} imported (replaced by hand?): import it again to take its new bytes, or restore it from Git",
                    changed.join(", ")
                ),
            ));
        }
    }
    for (name, is_dir) in &entries {
        let path = format!("{IMPORTS}/{name}");
        if *is_dir || !is_import_path(&path) {
            continue;
        }
        if !readers.contains_key(&path) && !placed.contains(&path) {
            issues.push(issue(
                "import_unused",
                vec![path.clone()],
                format!("no import feature reads {path}"),
            ));
        }
        let size = fs::metadata(root.join(&path)).map_or(0, |m| m.len());
        if size > LARGE_IMPORT {
            issues.push(issue(
                "import_large",
                vec![path.clone()],
                format!(
                    "{path} is {} MB: Git keeps every version of it whole, in every clone",
                    size / (1024 * 1024)
                ),
            ));
        }
    }
}

/// The files under `fonts/` and the texts that read them: a name that
/// isn't `<name>.ttf` or `<name>.otf` is unknown; a file a text names that
/// is missing, or isn't the bytes its hash says, is an error; one no text
/// reads is unused; one a text reads that Git doesn't track is
/// `font_untracked` (a clone wouldn't have it). Each listed sketch is
/// read as JSON, so one that fails to load is still read.
fn diagnose_fonts(root: &Path, parts: &[&str], issues: &mut Vec<Issue>) {
    use crate::doc::project::{FONTS, is_font_path};
    let is_font = |n: &str| is_font_path(&format!("{FONTS}/{n}"));
    let entries = names(&root.join(FONTS));
    classify(root, FONTS, &entries, |n, d| !d && is_font(n), &[], issues);
    // Each file's readers: a sketch file and the hash its texts recorded.
    let mut readers: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for part in parts {
        let Some(list) = listed(root, part) else {
            continue;
        };
        for fid in &list.features {
            let rel = format!("parts/{part}/features/{fid}.json");
            let Read::Json(v, _) = read(root, &rel) else {
                continue;
            };
            if v["type"] != "sketch" {
                continue;
            }
            let Some(entities) = v["entities"].as_object() else {
                continue;
            };
            for e in entities.values() {
                if e["type"] != "text" {
                    continue;
                }
                // Only a project font's path, as the project reads it:
                // anything else (absolute, `..`, outside `fonts/`) fails
                // the sketch's own read, and is never followed here.
                if let (Some(p), Some(h)) =
                    (e["font"]["file"].as_str(), e["font"]["blake3"].as_str())
                    && is_font_path(p)
                {
                    let by = readers.entry(p.to_owned()).or_default();
                    if !by.iter().any(|(f, x)| *f == rel && x == h) {
                        by.push((rel.clone(), h.to_owned()));
                    }
                }
            }
        }
    }
    let mut tracked_files: ryu_session::fresh::Files = BTreeMap::new();
    for (path, by) in &readers {
        let mut features: Vec<String> = by.iter().map(|(f, _)| f.clone()).collect();
        features.dedup();
        let Some(bytes) = font_bytes(root, path) else {
            issues.push(issue(
                "font_file_missing",
                [features.clone(), vec![path.clone()]].concat(),
                format!(
                    "{path} is missing or isn't a regular file, and {} set text in it: restore it from Git, or copy the font into fonts/ again",
                    features.join(", ")
                ),
            ));
            continue;
        };
        let now = blake3::hash(&bytes).to_hex().to_string();
        let mut changed: Vec<String> = by
            .iter()
            .filter(|(_, h)| *h != now)
            .map(|(f, _)| f.clone())
            .collect();
        changed.dedup();
        if !changed.is_empty() {
            issues.push(issue(
                "font_file_changed",
                [changed.clone(), vec![path.clone()]].concat(),
                format!(
                    "{path} isn't the font {} recorded: take its new bytes (the repair re-records its hash on every text set in it), or restore it from Git",
                    changed.join(", ")
                ),
            ));
        }
        tracked_files.insert(path.clone(), bytes.into());
    }
    for (name, is_dir) in &entries {
        let path = format!("{FONTS}/{name}");
        if !*is_dir && is_font(name) && !readers.contains_key(&path) {
            issues.push(issue(
                "font_unused",
                vec![path.clone()],
                format!("no text reads {path}"),
            ));
        }
    }
    if let Ok(Some(repo)) = crate::git::Repo::open(root)
        && let Ok(untracked) = repo.untracked(&tracked_files)
    {
        for path in untracked {
            issues.push(issue(
                "font_untracked",
                vec![path.clone()],
                format!(
                    "{path} isn't tracked by Git, and texts are set in it: a clone won't have it, so its rebuild won't reproduce there; `git add {path}`"
                ),
            ));
        }
    }
}

/// The bytes of project font `path` (`fonts/<name>.ttf` or `.otf`), when
/// it names one and is a file there, as the project loads it
/// ([`crate::doc::project::is_font_path`]; a link is followed, and a
/// device is no font): never a file outside the project's names, nor
/// one that never ends.
fn font_bytes(root: &Path, path: &str) -> Option<Vec<u8>> {
    let at = root.join(path);
    (crate::doc::project::is_font_path(path) && fs::metadata(&at).is_ok_and(|m| m.is_file()))
        .then(|| fs::read(&at).ok())
        .flatten()
}

/// Each assembly with fixed instances an import made that aren't where
/// the bytes in their file place them ([`crate::import::misplaced`]), in
/// a project that loads: its instance files, then the imported files.
fn diagnose_placements(root: &Path, issues: &mut Vec<Issue>) {
    let Ok(project) = Project::load(root) else {
        return;
    };
    let found = crate::import::misplaced(&project);
    for (assembly, files) in misplaced_by_assembly(&found) {
        let names: Vec<&str> = files
            .iter()
            .filter(|f| f.starts_with("parts/"))
            .map(|f| stem_of(f))
            .collect();
        let imports: Vec<&str> = files
            .iter()
            .filter(|f| f.starts_with("imports/"))
            .map(String::as_str)
            .collect();
        issues.push(issue(
            "import_misplaced",
            files.clone(),
            format!(
                "parts/{assembly}: fixed instance{} {} {} not where {} place{} {}: an `import --update` with those bytes would move {}",
                if names.len() == 1 { "" } else { "s" },
                names.join(", "),
                if names.len() == 1 { "is" } else { "are" },
                imports.join(" and "),
                if imports.len() == 1 { "s" } else { "" },
                if names.len() == 1 { "it" } else { "them" },
                if names.len() == 1 { "it" } else { "them" },
            ),
        ));
    }
}

/// [`crate::import::misplaced`] by assembly: each one's instance files,
/// then the imported files that place them.
pub(crate) fn misplaced_by_assembly(
    found: &[crate::import::Misplaced],
) -> BTreeMap<Id, Vec<String>> {
    let mut out: BTreeMap<Id, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for m in found {
        let (instances, imports) = out.entry(m.assembly.clone()).or_default();
        instances.push(format!("parts/{}/features/{}.json", m.assembly, m.instance));
        if !imports.contains(&m.file) {
            imports.push(m.file.clone());
        }
    }
    out.into_iter()
        .map(|(a, (mut i, mut f))| {
            f.sort();
            i.extend(f);
            (a, i)
        })
        .collect()
}

/// The instance files of `assembly` with the poses their imported files
/// give them: `import_misplaced`'s repair.
pub(crate) fn placed_writes(
    found: &[crate::import::Misplaced],
    assembly: &str,
) -> Vec<(String, Vec<u8>)> {
    found
        .iter()
        .filter(|m| m.assembly.as_str() == assembly)
        .map(|m| {
            (
                format!("parts/{}/features/{}.json", m.assembly, m.instance),
                canonical_bytes(&Feature::Instance(m.placed.clone()).to_json()),
            )
        })
        .collect()
}

/// Each assembly whose stored poses don't hold where its mates do, with
/// the instance files its repair writes.
fn diagnose_assemblies(builds: &mut Builds, parts: &[&str], issues: &mut Vec<Issue>) {
    let root = builds.root;
    let assembly = |part: &str| {
        matches!(read(root, &format!("parts/{part}/part.json")),
            Read::Json(v, _) if v["part_kind"] == "assembly")
    };
    let assemblies: Vec<&str> = parts.iter().copied().filter(|p| assembly(p)).collect();
    if assemblies.is_empty() {
        return;
    }
    for part in assemblies {
        let Some(writes) = builds.with(|s| stale_assembly(s, part)).flatten() else {
            continue;
        };
        let files: Vec<String> = writes.into_iter().map(|(rel, _)| rel).collect();
        issues.push(issue(
            "assembly_stale",
            files,
            format!("parts/{part}: its stored poses don't satisfy its mates"),
        ));
    }
}

/// `insert_behind`: an insert pinned to a label older than its source's
/// newest official one, repaired by `insert_update`; `not_found` for an
/// insert whose source part is gone, with no repair (design 521).
fn diagnose_inserts(builds: &mut Builds, issues: &mut Vec<Issue>) {
    builds.with(|s| inserts_in(s, issues));
}

/// [`diagnose_inserts`] in the session.
fn inserts_in(s: &mut Session, issues: &mut Vec<Issue>) {
    let inserts: Vec<(Id, Id, crate::doc::insert::Insert)> = s
        .project()
        .parts
        .iter()
        .flat_map(|(pid, p)| {
            p.order()
                .iter()
                .filter_map(move |fid| match p.features.get(fid) {
                    Some(Ok(Feature::Insert(i))) => Some((pid.clone(), fid.clone(), (**i).clone())),
                    _ => None,
                })
        })
        .collect();
    for (pid, fid, ins) in inserts {
        let file = format!("parts/{pid}/features/{fid}.json");
        if ins.rev.project().is_none() && !s.project().parts.contains_key(&ins.part) {
            issues.push(
                issue(
                    "not_found",
                    vec![file],
                    format!(
                        "{pid}/{fid} inserts {}, which isn't a part of the project",
                        ins.part
                    ),
                )
                .with("insert", json!(format!("{pid}/{fid}")))
                .with("part", json!(ins.part)),
            );
            continue;
        }
        let Some(label) = ins.rev.label() else {
            continue;
        };
        let Ok(Some(newest)) = crate::release::newest_official(s, &ins.part, ins.rev.project())
        else {
            continue;
        };
        if crate::release::is_newer(s, &newest, label).unwrap_or(false) {
            issues.push(
                issue(
                    "insert_behind",
                    vec![file],
                    format!(
                        "{pid}/{fid} inserts {} at label {label}; {newest} is official",
                        ins.part
                    ),
                )
                .with("insert", json!(format!("{pid}/{fid}")))
                .with("rev", ins.rev.to_json())
                .with("newest", json!(newest)),
            );
        }
    }
}

/// Each reference that follows a face or edge a later feature split or
/// merged (design 447): `reference_followed`, a warning with no repair,
/// since the name as written is the more robust one (it resolves again if
/// the split goes away). Only parts whose features name faces, edges or
/// vertices, or hold connectors, are rebuilt for it.
fn diagnose_followed(builds: &mut Builds, parts: &[&str], issues: &mut Vec<Issue>) {
    for part in parts {
        let Ok(id) = Id::parse(part, "part") else {
            continue;
        };
        let reads = builds.with(|s| {
            s.project().parts.get(&id).is_some_and(|p| {
                p.features.values().any(|f| {
                    f.as_ref()
                        .is_ok_and(|f| !f.references().is_empty() || !f.connectors().is_empty())
                })
            })
        });
        let Some(reads) = reads else {
            return;
        };
        if !reads {
            continue;
        }
        let Some((p, r)) = builds.rebuilt(part) else {
            continue;
        };
        for w in crate::reference::followed(&p, &r) {
            let feature = w["feature"].as_str().unwrap_or_default();
            issues.push(issue(
                "reference_followed",
                vec![format!("parts/{part}/features/{feature}.json")],
                format!(
                    "parts/{part}: {}; nothing to repair, or point it at a piece with `ryucad feature edit`",
                    w["message"].as_str().unwrap_or_default()
                ),
            ));
        }
    }
}

/// Parameters nothing reads (design 447): `parameter_unused`, a warning
/// with no repair, once for the project's and once per part, each listing
/// its unused parameters with the (unused) parameters that name each
/// (`read_by`), and `error` where one doesn't evaluate either. Read means
/// reached from a listed feature or an explode, through parameters, in
/// the files as they are (`doc::reads`). A name both scopes have is
/// `parameter_shadows`'s, never unused.
fn diagnose_unused(root: &Path, issues: &mut Vec<Issue>) {
    use crate::doc::project::PARAMETERS;
    use crate::doc::reads::{self, ReadBy};
    let src = Folder(root);
    let found = reads::in_source(&src);
    let project = reads::parameters_in(&src, PARAMETERS);
    let project_env = project.env();
    let owns: BTreeMap<&Id, ParametersFile> = found
        .parts
        .keys()
        .map(|id| {
            (
                id,
                reads::parameters_in(&src, &format!("parts/{id}/{PARAMETERS}")),
            )
        })
        .collect();
    let list = |by: &ReadBy, file: &ParametersFile, env: &Env, shadow: &dyn Fn(&str) -> bool| {
        by.iter()
            .filter(|(n, r)| r.is_empty() && !shadow(n))
            .map(|(n, _)| {
                let mut v = json!({"name": n, "read_by": reads::named_by(file, n)});
                if let Err(e) = env.get(n) {
                    v["error"] = json!(e.code);
                }
                v
            })
            .collect::<Vec<Value>>()
    };
    let names = |l: &[Value]| {
        l.iter()
            .filter_map(|v| v["name"].as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let shadowed = |n: &str| owns.values().any(|f| f.parameters.contains_key(n));
    let unused = list(&found.project, &project, &project_env, &shadowed);
    if !unused.is_empty() {
        let message = format!(
            "{PARAMETERS}: nothing reads {}: changing them moves no part; delete one with `ryucad param delete --project NAME`, its readers first",
            names(&unused)
        );
        issues.push(
            issue("parameter_unused", vec![PARAMETERS.to_owned()], message)
                .with("scope", json!("project"))
                .with("parameters", json!(unused)),
        );
    }
    for (id, own) in &owns {
        let env = Env::within(&own.parameters, &project_env);
        let theirs = |n: &str| project.parameters.contains_key(n);
        let unused = list(&found.parts[*id], own, &env, &theirs);
        if unused.is_empty() {
            continue;
        }
        let at = format!("parts/{id}/{PARAMETERS}");
        let message = format!(
            "{at}: nothing reads {}: changing them moves no result; delete one with `ryucad param delete {id} NAME`, its readers first",
            names(&unused)
        );
        issues.push(
            issue("parameter_unused", vec![at], message)
                .with("part", json!(id))
                .with("parameters", json!(unused)),
        );
    }
}

/// Each assembly's item numbers, in a project that loads: placed parts
/// with none, numbers shared, numbers of parts it no longer places
/// ([`ryupdm::items::faults`]).
fn diagnose_items(issues: &mut Vec<Issue>, root: &Path) {
    let Ok(project) = Project::load(root) else {
        return;
    };
    for (id, part) in &project.parts {
        for e in ryupdm::items::faults(id, part) {
            let code = match e.code {
                Code::BomItemMissing => "bom_item_missing",
                Code::BomItemDuplicate => "bom_item_duplicate",
                _ => "bom_item_unused",
            };
            issues.push(issue(
                code,
                vec![format!("parts/{id}/part.json")],
                e.message,
            ));
        }
    }
}

/// The instance files of assembly `part` as they would be with its poses
/// solved, when its stored poses are stale and its mates hold where they
/// are solved; `None` otherwise.
fn stale_assembly(session: &mut Session, part: &str) -> Option<Vec<(String, Vec<u8>)>> {
    let id = Id::parse(part, "part").ok()?;
    let r = session.rebuilt(&id).ok()?.clone();
    let solve = r.solve.as_ref()?;
    if !solve.stale() || !solve.report.converged {
        return None;
    }
    let p = session.project().part(&id).ok()?.clone();
    let moved = crate::mate::Moved {
        result: r,
        held: false,
        moves: Vec::new(),
    };
    Some(
        moved
            .writes(&p)
            .into_iter()
            .map(|(fid, f)| {
                (
                    format!("parts/{part}/features/{fid}.json"),
                    canonical_bytes(&f.to_json()),
                )
            })
            .collect(),
    )
}

/// The drawing lint's preferences (plan 9.C): a file that doesn't read
/// (a rule it doesn't know, a weight out of range) is `invalid_document`,
/// one not written canonically `non_canonical`.
fn diagnose_drawing_lint(root: &Path, issues: &mut Vec<Issue>) {
    use crate::doc::drawing_lint::{DRAWING_LINT, Prefs};
    match read(root, DRAWING_LINT) {
        Read::Missing => {}
        Read::Bad(i) => issues.push(i),
        Read::Json(v, canonical) => match Prefs::from_json(&v, &crate::drawing::lint::known) {
            Ok(_) if !canonical => issues.push(non_canonical(DRAWING_LINT)),
            Ok(_) => {}
            Err(e) => issues.push(document_issue(DRAWING_LINT, &e)),
        },
    }
}

/// The project's hole standards: a table that doesn't read (a value it
/// restates from a built-in is `invalid_document` with `reason:
/// shadows_builtin`) or isn't canonical.
fn diagnose_hole_standards(root: &Path, issues: &mut Vec<Issue>) {
    use crate::doc::hole_standards::{HOLE_STANDARDS, HoleStandards};
    match read(root, HOLE_STANDARDS) {
        Read::Missing => {}
        Read::Bad(i) => issues.push(i),
        Read::Json(v, canonical) => match HoleStandards::from_json(&v) {
            Ok(_) if !canonical => issues.push(non_canonical(HOLE_STANDARDS)),
            Ok(_) => {}
            Err(e) => {
                let mut i = document_issue(HOLE_STANDARDS, &e);
                // `shadows_builtin` names what to take out.
                if let Some(r) = e.details.get("reason") {
                    i.details.insert("reason".into(), r.clone());
                }
                issues.push(i);
            }
        },
    }
}

/// `components.json` (ryucad 46.D): a table that doesn't read, or isn't
/// canonical.
fn diagnose_components(root: &Path, issues: &mut Vec<Issue>) {
    use crate::doc::components::{COMPONENTS, from_json};
    match read(root, COMPONENTS) {
        Read::Missing => {}
        Read::Bad(i) => issues.push(i),
        Read::Json(v, canonical) => match from_json(&v) {
            Ok(_) if !canonical => issues.push(non_canonical(COMPONENTS)),
            Ok(_) => {}
            Err(e) => issues.push(document_issue(COMPONENTS, &e)),
        },
    }
}

/// The material library: a file that doesn't read, and, when it reads,
/// each part whose PDM `material` property names no material of it
/// (`material_unknown`: its mass properties would have no density).
fn diagnose_materials(root: &Path, parts: &[&str], issues: &mut Vec<Issue>) {
    use crate::doc::materials::{MATERIALS, Materials};
    let library = match read(root, MATERIALS) {
        Read::Missing => return,
        Read::Bad(i) => return issues.push(i),
        Read::Json(v, canonical) => match Materials::from_json(&v) {
            Ok(m) => {
                if !canonical {
                    issues.push(non_canonical(MATERIALS));
                }
                m
            }
            Err(e) => return issues.push(document_issue(MATERIALS, &e)),
        },
    };
    for part in parts {
        let Ok(id) = Id::parse(part, "part") else {
            continue;
        };
        let Ok(props) = ryupdm::props::read(&Folder(root), &id) else {
            continue;
        };
        if let Some(name) = props.values.get("material").and_then(Value::as_str)
            && !library.materials.contains_key(name)
        {
            issues.push(issue(
                "material_unknown",
                vec![format!("parts/{part}/properties.json"), MATERIALS.to_owned()],
                format!(
                    "part {part}'s material {name:?} isn't in {MATERIALS}: add it with `ryucad materials set`, or change the part's material"
                ),
            ));
        }
    }
}

/// ryupdm's files: its settings and each part's properties read as they
/// should, the properties fit the settings, and a project that uses PDM
/// has its ID.
fn diagnose_pdm(root: &Path, manifest: Option<&Manifest>, parts: &[&str], issues: &mut Vec<Issue>) {
    let config_ok = match read(root, PDM_CONFIG) {
        Read::Missing => true,
        Read::Bad(i) => {
            issues.push(i);
            false
        }
        Read::Json(v, canonical) => match ryupdm::config::Config::from_json(&v) {
            Ok(_) => {
                if !canonical {
                    issues.push(non_canonical(PDM_CONFIG));
                }
                true
            }
            Err(e) => {
                issues.push(document_issue(PDM_CONFIG, &e));
                false
            }
        },
    };
    for part in parts {
        let rel = format!("parts/{part}/properties.json");
        match read(root, &rel) {
            Read::Missing => {}
            Read::Bad(i) => issues.push(i),
            Read::Json(v, canonical) => match ryupdm::props::Properties::from_json(&v) {
                Ok(_) if !canonical => issues.push(non_canonical(&rel)),
                Ok(_) => {}
                Err(e) => issues.push(document_issue(&rel, &e)),
            },
        }
    }
    // Properties are judged against readable settings, in a project that
    // loads; a file that can't be read is reported above instead.
    if let (true, Ok(project)) = (config_ok, Project::load(root)) {
        let pdm = ryupdm::props::Pdm::read(&Folder(root), &project);
        for (id, p) in &pdm.parts {
            for f in &p.faults {
                let code = match f.code {
                    Code::PropertyUnknown => "property_unknown",
                    Code::PropertyInvalid => "property_invalid",
                    Code::PartNumberInvalid => "part_number_invalid",
                    _ => "part_number_duplicate",
                };
                let mut files = vec![format!("parts/{id}/properties.json")];
                if let Some(others) = f.details["parts"].as_array() {
                    files.extend(
                        others
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|o| format!("parts/{o}/properties.json")),
                    );
                }
                issues.push(issue(code, files, f.message.clone()));
            }
        }
    }
    let uses_pdm = root.join(PDM_CONFIG).is_file() || crate::pdm::released(root);
    if uses_pdm && manifest.is_some_and(|m| m.project.is_none()) {
        let mut files = vec![MANIFEST.to_owned()];
        if root.join(PDM_CONFIG).is_file() {
            files.push(PDM_CONFIG.to_owned());
        }
        issues.push(issue(
            "project_id_missing",
            files,
            format!("the project uses ryupdm but {MANIFEST} has no project ID"),
        ));
    }
}

/// The manifest's dependencies and `ryucad.lock`: a dependency badly
/// written or with this project's own ID; a lock that doesn't read (or
/// isn't canonical); and, judged from the dependency cache in a project
/// that loads, labels the working files reach that the lock lacks
/// (`dependency_unlocked`, after a merge or a hand edit) and labels it
/// holds that nothing reaches (`lock_unused`), each one issue listing them.
fn diagnose_deps(builds: &mut Builds, manifest: Option<&Manifest>, issues: &mut Vec<Issue>) {
    use crate::doc::lock::{LOCK, Lock};
    let root = builds.root;
    if let Some(m) = manifest {
        for e in crate::doc::deps::faults(m.project.as_ref(), &m.dependencies) {
            let code = match e.code {
                Code::ProjectIdDuplicate => "project_id_duplicate",
                _ => "dependency_invalid",
            };
            issues.push(issue(code, vec![MANIFEST.to_owned()], e.message));
        }
    }
    let lock_ok = match read(root, LOCK) {
        Read::Missing => true,
        Read::Bad(i) => {
            issues.push(i);
            false
        }
        Read::Json(v, canonical) => match Lock::from_json(&v) {
            Ok(_) => {
                if !canonical {
                    issues.push(non_canonical(LOCK));
                }
                true
            }
            Err(e) => {
                issues.push(issue(
                    "lock_invalid",
                    vec![LOCK.to_owned()],
                    format!("{LOCK} doesn't read: {}", e.message),
                ));
                false
            }
        },
    };
    if !lock_ok {
        return;
    }
    let Some(judged) = builds.with(|s| crate::deps::judged(s).ok()).flatten() else {
        return;
    };
    let text = |labels: &[ryupdm::deps::lock::Wanted]| {
        labels
            .iter()
            .map(|(p, part, l)| format!("{part}@{l} of {p}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !judged.unlocked.is_empty() {
        issues.push(issue(
            "dependency_unlocked",
            vec![LOCK.to_owned()],
            format!(
                "the assemblies place what {LOCK} doesn't hold: {}",
                text(&judged.unlocked)
            ),
        ));
    }
    if !judged.unused.is_empty() {
        issues.push(issue(
            "lock_unused",
            vec![LOCK.to_owned()],
            format!("{LOCK} holds what nothing places: {}", text(&judged.unused)),
        ));
    }
}

/// ryupdm's release records: `releases/` holds a folder per part ID and
/// in it only records, each of which reads as a record of the part and
/// label its path gives. Whether they agree with the parts and history is
/// `release check`'s to say.
fn diagnose_releases(root: &Path, issues: &mut Vec<Issue>) {
    use crate::doc::project::RELEASES;
    use ryupdm::record::parse_name;
    let dirs = names(&root.join(RELEASES));
    classify(
        root,
        RELEASES,
        &dirs,
        |n, d| d && Id::parse(n, "part").is_ok(),
        &[],
        issues,
    );
    for (dir, _) in dirs
        .iter()
        .filter(|(n, d)| *d && Id::parse(n, "part").is_ok())
    {
        let at = format!("{RELEASES}/{dir}");
        let files = names(&root.join(RELEASES).join(dir));
        let labels: Vec<String> = files
            .iter()
            .filter_map(|(n, d)| (!d).then(|| parse_name(n)).flatten())
            .map(|(l, k)| match k {
                ryupdm::record::Kind::Release => l,
                ryupdm::record::Kind::Obsolete => format!("{l}.obsolete"),
            })
            .collect();
        let originals: Vec<&str> = labels.iter().map(String::as_str).collect();
        classify(
            root,
            &at,
            &files,
            |n, d| !d && parse_name(n).is_some(),
            &originals,
            issues,
        );
    }
    let Ok(records) = ryupdm::record::Records::read(&Folder(root)) else {
        return;
    };
    for e in &records.entries {
        match read(root, &e.path) {
            Read::Missing => {}
            Read::Bad(i) => issues.push(i),
            Read::Json(_, canonical) => match &e.record {
                Err(err) => issues.push(document_issue(&e.path, err)),
                Ok(_) if !canonical => issues.push(non_canonical(&e.path)),
                Ok(_) => {}
            },
        }
    }
}

/// The project ID a release record names, if any does: the first in path
/// order.
fn recorded_project(root: &Path) -> Option<ProjectId> {
    let mut paths: Vec<std::path::PathBuf> = fs::read_dir(root.join(crate::pdm::RELEASES))
        .ok()?
        .flatten()
        .flat_map(|d| fs::read_dir(d.path()).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    paths.iter().find_map(|p| {
        let v = canonical::parse(&fs::read_to_string(p).ok()?).ok()?;
        ProjectId::parse(v["project"].as_str()?).ok()
    })
}

/// An ID for a project that lost its own and has no record naming one:
/// drawn from its folder and the files involved, so the repair doctor
/// reports is the repair it makes.
fn derived_project(root: &Path, files: &[String]) -> ProjectId {
    let mut h = blake3::Hasher::new();
    h.update(b"ryupdm.project\0");
    h.update(root.to_string_lossy().as_bytes());
    for f in files {
        h.update(&[0]);
        h.update(&fs::read(root.join(f)).unwrap_or_default());
    }
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&h.finalize().as_bytes()[..16]);
    ProjectId::from_bytes(bytes)
}

/// In a repository: what lets Git read and merge the project's files
/// through ryucad, and refuse a merge commit while the merge is unresolved.
fn diagnose_git(root: &Path, issues: &mut Vec<Issue>) {
    use crate::drivers::{ATTRIBUTES, Hook};
    let Some(setup) = crate::drivers::setup(root) else {
        return;
    };
    let text = fs::read_to_string(root.join(ATTRIBUTES));
    let missing = crate::drivers::missing_for(
        text.as_deref().unwrap_or_default(),
        crate::drivers::has_imports(root),
    );
    if !missing.is_empty() {
        // Each line whole and quoted: a line's pattern may be a file name
        // (`.gitattributes text eol=lf`), which read bare looked like the
        // message naming the file twice (issue #163).
        let what = if text.is_err() {
            format!("there is no {ATTRIBUTES}")
        } else {
            let quoted: Vec<String> = missing.iter().map(|l| format!("\"{l}\"")).collect();
            match quoted.split_last() {
                Some((last, [])) => format!("{ATTRIBUTES} lacks the line {last}"),
                Some((last, rest)) => {
                    format!(
                        "{ATTRIBUTES} lacks the lines {} and {last}",
                        rest.join(", ")
                    )
                }
                None => unreachable!(),
            }
        };
        issues.push(issue(
            "gitattributes_missing",
            vec![ATTRIBUTES.to_owned()],
            format!("{what}: Git won't read or merge the project's files through ryucad"),
        ));
    }
    if !setup.missing.is_empty() {
        let renames = setup.missing.contains(&crate::drivers::RENAMES);
        let drivers: Vec<&str> = setup
            .missing
            .iter()
            .copied()
            .filter(|k| *k != crate::drivers::RENAMES)
            .collect();
        let mut why = Vec::new();
        if !drivers.is_empty() {
            why.push(format!("Git has no {}", drivers.join(" or ")));
        }
        if renames {
            why.push(format!(
                "{} isn't false, so Git can take a deleted feature and an added one for a rename and merge them past ryucad",
                crate::drivers::RENAMES
            ));
        }
        issues.push(issue(
            "git_drivers_missing",
            Vec::new(),
            format!("{}: run `ryucad git install`", why.join("; ")),
        ));
    }
    let line = crate::drivers::hook_line().unwrap_or_default();
    for (name, hook) in setup.hooks {
        match hook {
            Hook::Installed(_) => {}
            Hook::Missing(p) => issues.push(issue(
                "git_hook_missing",
                Vec::new(),
                format!(
                    "this clone has no {name} hook ({}): a merge can be committed while it leaves the model broken; run `ryucad git install`",
                    p.display()
                ),
            )),
            Hook::HooksPath(p) => issues.push(issue(
                "git_hook_missing",
                Vec::new(),
                format!(
                    "core.hooksPath is set and its {name} hook ({}) doesn't run ryucad's merge check; add this line to it: {line}",
                    p.display()
                ),
            )),
            Hook::Foreign(p) => issues.push(issue(
                "git_hook_foreign",
                Vec::new(),
                format!(
                    "the {name} hook ({}) is another tool's, so ryucad left it alone; add this line to it: {line}",
                    p.display()
                ),
            )),
        }
    }
}

fn non_canonical(rel: &str) -> Issue {
    issue(
        "non_canonical",
        vec![rel.to_owned()],
        format!("{rel} isn't in canonical form (edited by hand?)"),
    )
}

/// The project's own parameters: a file that doesn't read, and the scope
/// around every part's (failing every name it would give when it doesn't
/// read, so that is reported once, here).
fn diagnose_parameters(root: &Path, issues: &mut Vec<Issue>) -> Env {
    use crate::doc::project::PARAMETERS;
    match read(root, PARAMETERS) {
        Read::Missing => Env::empty(),
        Read::Bad(i) => {
            issues.push(i);
            Env::broken(Error::new(Code::InvalidJson, "unreadable").with("parameters", PARAMETERS))
        }
        Read::Json(v, canonical) => match ParametersFile::from_json(&v) {
            Ok(p) => {
                if !canonical {
                    issues.push(non_canonical(PARAMETERS));
                }
                p.env()
            }
            Err(e) => {
                issues.push(document_issue(PARAMETERS, &e));
                Env::broken(e.with("parameters", PARAMETERS))
            }
        },
    }
}

fn diagnose_part(
    builds: &mut Builds,
    part: &str,
    unit: Unit,
    project: &Env,
    issues: &mut Vec<Issue>,
) {
    let root = builds.root;
    let dir = format!("parts/{part}");
    let index = format!("{dir}/part.json");
    let entries = names(&root.join(&dir));
    classify(
        root,
        &dir,
        &entries,
        |n, d| {
            (n == "part.json" && !d)
                || (n == "parameters.json" && !d)
                || (n == "properties.json" && !d)
                || (n == "features" && d)
                || (n == crate::doc::views::VIEWS && d)
                || (n == crate::doc::explode::EXPLODES && d)
                || (n == crate::doc::motion::MOTIONS && d)
                || (n == crate::doc::drawing::DRAWINGS && d)
                || (n == crate::doc::appearance::APPEARANCE && !d)
                || (n == crate::doc::manufacture::MANUFACTURE && !d)
        },
        &[
            "part",
            "parameters",
            "properties",
            "appearance",
            "manufacture",
        ],
        issues,
    );
    diagnose_views(root, &dir, issues);
    diagnose_drawings(root, &dir, issues);
    diagnose_manufacture(root, &dir, issues);
    if builds.asked(part) {
        diagnose_appearance(builds, part, issues);
        diagnose_explodes(builds, part, issues);
        diagnose_motions(builds, part, issues);
    }
    let params = format!("{dir}/parameters.json");
    // Features are checked against the parameters; when those can't be
    // read, that is reported once, not again for every feature.
    let env = match read(root, &params) {
        Read::Missing => project.clone(),
        Read::Bad(i) => {
            issues.push(i);
            Env::broken(Error::new(Code::InvalidJson, "unreadable").with("parameters", &params))
        }
        Read::Json(v, canonical) => match ParametersFile::from_json(&v) {
            Ok(p) => {
                if !canonical {
                    issues.push(non_canonical(&params));
                }
                let env = Env::within(&p.parameters, project);
                // A name means one thing everywhere: no automatic repair,
                // since renaming would rename what reads it.
                for name in p.parameters.keys().filter(|n| env.outer_has(n)) {
                    issues.push(issue(
                        "parameter_shadows",
                        vec![params.clone(), crate::doc::project::PARAMETERS.to_owned()],
                        format!(
                            "{params}: {name} is a project parameter too; rename one of them with `ryucad param rename`"
                        ),
                    ));
                }
                env
            }
            Err(e) => {
                issues.push(document_issue(&params, &e));
                Env::broken(e.with("parameters", &params))
            }
        },
    };
    let fdir = format!("{dir}/features");
    let files = names(&root.join(&fdir));
    let feature_ids: Vec<&str> = files
        .iter()
        .filter_map(|(n, d)| {
            (!d).then_some(n.strip_suffix(".json")?)
                .filter(|s| Id::parse(s, "feature").is_ok())
        })
        .collect();
    classify(
        root,
        &fdir,
        &files,
        |n, d| {
            !d && n
                .strip_suffix(".json")
                .is_some_and(|s| Id::parse(s, "feature").is_ok())
        },
        &feature_ids,
        issues,
    );
    let mut in_part: Option<BTreeMap<String, Vec<String>>> = None;
    for f in &feature_ids {
        let rel = format!("{fdir}/{f}.json");
        match read(root, &rel) {
            Read::Missing => {}
            Read::Bad(i) => issues.push(i),
            Read::Json(v, canonical) => match Feature::from_json(&v, unit, &env) {
                Ok(feature) => {
                    if !canonical {
                        issues.push(non_canonical(&rel));
                    }
                    // A sketch that reads other features is judged in its
                    // part, rebuilt once for all of them.
                    let reads = feature
                        .sketch()
                        .is_some_and(crate::doc::sketch::Sketch::reads_others);
                    let stale = if !builds.asked(part) {
                        None
                    } else if reads {
                        let in_part = in_part.get_or_insert_with(|| stale_in_part(builds, part));
                        in_part.get(*f).cloned()
                    } else {
                        solved_sketch(f, &feature).map(|_| Vec::new())
                    };
                    if let Some(inputs) = stale {
                        // Its parameters and what it reads are part of why,
                        // and of the repair's basis.
                        let mut files = vec![rel.clone()];
                        if root.join(&params).is_file() {
                            files.push(params.clone());
                        }
                        let project = crate::doc::project::PARAMETERS;
                        if root.join(project).is_file() {
                            files.push(project.to_owned());
                        }
                        files.extend(inputs);
                        issues.push(issue(
                            "sketch_stale",
                            files,
                            format!("{rel}: its stored positions don't satisfy its constraints"),
                        ));
                    }
                }
                Err(e) if e.details.get("parameters").is_some() => {}
                Err(e) if e.code == Code::ParameterShadows => {}
                Err(e) => issues.push(document_issue(&rel, &e)),
            },
        }
    }
    let listed = match read(root, &index) {
        Read::Missing => {
            if !feature_ids.is_empty() {
                issues.push(issue(
                    "missing_part_index",
                    vec![index.clone()],
                    format!(
                        "{index} is missing, but {} feature file(s) remain",
                        feature_ids.len()
                    ),
                ));
            } else {
                issues.push(issue(
                    "missing_part_index",
                    vec![index.clone()],
                    format!("{index} is missing"),
                ));
            }
            return;
        }
        Read::Bad(i) => {
            issues.push(i);
            return;
        }
        Read::Json(v, canonical) => match PartFile::from_json(&v) {
            Ok(p) => {
                if !canonical {
                    issues.push(non_canonical(&index));
                }
                p.features
            }
            Err(e) => {
                issues.push(document_issue(&index, &e));
                return;
            }
        },
    };
    for f in &listed {
        if !feature_ids.contains(&f.as_str()) {
            let rel = format!("{fdir}/{f}.json");
            issues.push(issue(
                "listed_feature_missing",
                vec![rel.clone(), index.clone()],
                format!("{index} lists {f}, but {rel} is missing"),
            ));
        }
    }
    for f in &feature_ids {
        if !listed.iter().any(|l| l.as_str() == *f) {
            let rel = format!("{fdir}/{f}.json");
            issues.push(issue(
                "orphan_feature",
                vec![rel.clone(), index.clone()],
                format!("{rel} isn't listed in {index}"),
            ));
        }
    }
}

/// The project's annotations: each file that doesn't read is
/// `invalid_document`, one not written canonically `non_canonical`,
/// anything else in the folder `unknown_file`. An annotation never fails
/// a rebuild: nothing builds from it. Pins that no longer resolve are
/// `annotation list`'s `outdated`, not a doctor issue.
fn diagnose_annotations(root: &Path, issues: &mut Vec<Issue>) {
    use crate::doc::annotation::{ANNOTATIONS, Annotation, check_id};
    let files = names(&root.join(ANNOTATIONS));
    let ids: Vec<&str> = files
        .iter()
        .filter_map(|(n, d)| {
            (!d).then_some(n.strip_suffix(".json")?)
                .filter(|s| check_id(s).is_ok())
        })
        .collect();
    classify(
        root,
        ANNOTATIONS,
        &files,
        |n, d| !d && n.strip_suffix(".json").is_some_and(|s| check_id(s).is_ok()),
        &ids,
        issues,
    );
    for id in &ids {
        let rel = format!("{ANNOTATIONS}/{id}.json");
        match read(root, &rel) {
            Read::Missing => {}
            Read::Bad(i) => issues.push(i),
            Read::Json(json, canonical) => match Annotation::from_json(&json) {
                Ok(a) if a.id.as_str() != *id => issues.push(document_issue(
                    &rel,
                    &Error::new(
                        Code::InvalidDocument,
                        format!("{rel} holds annotation {}", a.id),
                    )
                    .with("pointer", "/id"),
                )),
                Ok(_) if !canonical => issues.push(non_canonical(&rel)),
                Ok(_) => {}
                Err(e) => issues.push(document_issue(&rel, &e)),
            },
        }
    }
}

/// `measures/` (35.E), as `annotations/` is checked.
fn diagnose_measures(root: &Path, issues: &mut Vec<Issue>) {
    use crate::doc::annotation::check_id;
    use crate::doc::measure::{MEASURES, Saved};
    let files = names(&root.join(MEASURES));
    let ids: Vec<&str> = files
        .iter()
        .filter_map(|(n, d)| {
            (!d).then_some(n.strip_suffix(".json")?)
                .filter(|s| check_id(s).is_ok())
        })
        .collect();
    classify(
        root,
        MEASURES,
        &files,
        |n, d| !d && n.strip_suffix(".json").is_some_and(|s| check_id(s).is_ok()),
        &ids,
        issues,
    );
    for id in &ids {
        let rel = format!("{MEASURES}/{id}.json");
        match read(root, &rel) {
            Read::Missing => {}
            Read::Bad(i) => issues.push(i),
            Read::Json(json, canonical) => match Saved::from_json(&json) {
                Ok(a) if a.id.as_str() != *id => issues.push(document_issue(
                    &rel,
                    &Error::new(
                        Code::InvalidDocument,
                        format!("{rel} holds measurement {}", a.id),
                    )
                    .with("pointer", "/id"),
                )),
                Ok(_) if !canonical => issues.push(non_canonical(&rel)),
                Ok(_) => {}
                Err(e) => issues.push(document_issue(&rel, &e)),
            },
        }
    }
}

/// A part's drawings: each file that doesn't read is `invalid_document`,
/// one not written canonically `non_canonical`, anything else in the
/// folder `unknown_file`. A drawing never fails a rebuild: nothing builds
/// from it.
fn diagnose_drawings(root: &Path, dir: &str, issues: &mut Vec<Issue>) {
    use crate::doc::drawing::{DRAWINGS, DrawingFile, check_id};
    let ddir = format!("{dir}/{DRAWINGS}");
    json_files(root, &ddir, check_id, DrawingFile::from_json, issues);
}

/// How a part is made: a file that doesn't read is `invalid_json`,
/// `invalid_document` or `format_too_new`, one not written canonically
/// `non_canonical`. Nothing builds from it, so nothing else would say.
fn diagnose_manufacture(root: &Path, dir: &str, issues: &mut Vec<Issue>) {
    use crate::doc::manufacture::{MANUFACTURE, ManufactureFile};
    let rel = format!("{dir}/{MANUFACTURE}");
    match read(root, &rel) {
        Read::Missing => {}
        Read::Bad(i) => issues.push(i),
        Read::Json(v, canonical) => match ManufactureFile::from_json(&v) {
            Ok(_) if canonical => {}
            Ok(_) => issues.push(non_canonical(&rel)),
            Err(e) => issues.push(document_issue(&rel, &e)),
        },
    }
}

/// The project's drawing templates, as a part's drawings: `invalid_document`,
/// `non_canonical` and `unknown_file`.
fn diagnose_templates(root: &Path, issues: &mut Vec<Issue>) {
    use crate::doc::drawing_template::{TEMPLATES, Template, check_id};
    json_files(root, TEMPLATES, check_id, Template::from_json, issues);
}

/// A folder of `<id>.json` files of one kind: each that doesn't read (by
/// `from_json`) is `invalid_document`, one not written canonically
/// `non_canonical`, and anything else in the folder `unknown_file`.
fn json_files<T>(
    root: &Path,
    dir: &str,
    check_id: fn(&str) -> crate::error::Result<Id>,
    from_json: fn(&Value) -> crate::error::Result<T>,
    issues: &mut Vec<Issue>,
) {
    let files = names(&root.join(dir));
    let ids: Vec<&str> = files
        .iter()
        .filter_map(|(n, d)| {
            (!d).then_some(n.strip_suffix(".json")?)
                .filter(|s| check_id(s).is_ok())
        })
        .collect();
    classify(
        root,
        dir,
        &files,
        |n, d| !d && n.strip_suffix(".json").is_some_and(|s| check_id(s).is_ok()),
        &ids,
        issues,
    );
    for id in &ids {
        let rel = format!("{dir}/{id}.json");
        match read(root, &rel) {
            Read::Missing => {}
            Read::Bad(i) => issues.push(i),
            Read::Json(json, canonical) => match from_json(&json) {
                Ok(_) if !canonical => issues.push(non_canonical(&rel)),
                Ok(_) => {}
                Err(e) => issues.push(document_issue(&rel, &e)),
            },
        }
    }
}

/// A part's named views: each file that doesn't read (or takes a
/// standard view's name) is `invalid_document`, one not written
/// canonically `non_canonical`, anything else in the folder
/// `unknown_file`. A view never fails a rebuild: nothing builds from it.
fn diagnose_views(root: &Path, dir: &str, issues: &mut Vec<Issue>) {
    use crate::doc::views::{VIEWS, ViewFile, check_id};
    let vdir = format!("{dir}/{VIEWS}");
    let files = names(&root.join(&vdir));
    let ids: Vec<&str> = files
        .iter()
        .filter_map(|(n, d)| {
            (!d).then_some(n.strip_suffix(".json")?)
                .filter(|s| Id::parse(s, "view").is_ok())
        })
        .collect();
    classify(
        root,
        &vdir,
        &files,
        |n, d| {
            !d && n
                .strip_suffix(".json")
                .is_some_and(|s| Id::parse(s, "view").is_ok())
        },
        &ids,
        issues,
    );
    for v in &ids {
        let rel = format!("{vdir}/{v}.json");
        match read(root, &rel) {
            Read::Missing => {}
            Read::Bad(i) => issues.push(i),
            Read::Json(json, canonical) => {
                match check_id(v).and_then(|_| ViewFile::from_json(&json)) {
                    Ok(_) if !canonical => issues.push(non_canonical(&rel)),
                    Ok(_) => {}
                    Err(e) => issues.push(document_issue(&rel, &e)),
                }
            }
        }
    }
}

/// An assembly's explodes: each file that doesn't read (against the
/// assembly's parameters, or in a part that isn't an assembly) is
/// `invalid_document`, one not written canonically `non_canonical`,
/// anything else in the folder `unknown_file`, and each step's instance
/// path the assembly no longer places `explode_unresolved`, a warning
/// with no repair. An explode never fails a rebuild.
fn diagnose_explodes(builds: &mut Builds, part: &str, issues: &mut Vec<Issue>) {
    use crate::doc::explode::{EXPLODES, check_id};
    let root = builds.root;
    let edir = format!("parts/{part}/{EXPLODES}");
    let files = names(&root.join(&edir));
    let ids: Vec<&str> = files
        .iter()
        .filter_map(|(n, d)| {
            (!d).then_some(n.strip_suffix(".json")?)
                .filter(|s| check_id(s).is_ok())
        })
        .collect();
    classify(
        root,
        &edir,
        &files,
        |n, d| !d && n.strip_suffix(".json").is_some_and(|s| check_id(s).is_ok()),
        &ids,
        issues,
    );
    let pid = Id::parse(part, "part").ok();
    for e in &ids {
        let rel = format!("{edir}/{e}.json");
        let canonical = match read(root, &rel) {
            Read::Missing => continue,
            Read::Bad(i) => {
                issues.push(i);
                continue;
            }
            Read::Json(_, canonical) => canonical,
        };
        // Read as the session reads it: against the assembly's parameters.
        let read = builds.with(|s| {
            let p = pid.as_ref().and_then(|id| s.project().parts.get(id))?;
            p.explodes.get(&Id::parse(e, "explode").ok()?).cloned()
        });
        let read = read.flatten();
        match read {
            Some(Err(err)) => issues.push(document_issue(&rel, &err)),
            Some(Ok(_)) => {
                if !canonical {
                    issues.push(non_canonical(&rel));
                }
                let pid = pid.clone().expect("found above");
                if let Some(Ok(r)) = builds.with(|s| crate::explode::resolve(s, &pid, e)) {
                    for w in r.warnings {
                        let message = format!(
                            "{}; take it out with `ryucad explode save {part} {e} --steps …`",
                            w["message"].as_str().unwrap_or_default()
                        );
                        issues.push(issue("explode_unresolved", vec![rel.clone()], message));
                    }
                }
            }
            None => {}
        }
    }
}

/// An assembly's motions: each file that doesn't read (against the
/// assembly's parameters, or in a part that isn't an assembly) is
/// `invalid_document`, one not written canonically `non_canonical`,
/// anything else in the folder `unknown_file`, and one whose drives
/// name what the assembly no longer has `motion_unresolved`, a warning
/// with no repair. A motion never fails a rebuild.
fn diagnose_motions(builds: &mut Builds, part: &str, issues: &mut Vec<Issue>) {
    use crate::doc::motion::{MOTIONS, check_id};
    let root = builds.root;
    let mdir = format!("parts/{part}/{MOTIONS}");
    let files = names(&root.join(&mdir));
    let ids: Vec<&str> = files
        .iter()
        .filter_map(|(n, d)| {
            (!d).then_some(n.strip_suffix(".json")?)
                .filter(|s| check_id(s).is_ok())
        })
        .collect();
    classify(
        root,
        &mdir,
        &files,
        |n, d| !d && n.strip_suffix(".json").is_some_and(|s| check_id(s).is_ok()),
        &ids,
        issues,
    );
    let pid = Id::parse(part, "part").ok();
    for m in &ids {
        let rel = format!("{mdir}/{m}.json");
        let canonical = match read(root, &rel) {
            Read::Missing => continue,
            Read::Bad(i) => {
                issues.push(i);
                continue;
            }
            Read::Json(_, canonical) => canonical,
        };
        let read = builds.with(|s| {
            let p = pid.as_ref().and_then(|id| s.project().parts.get(id))?;
            p.motions.get(&Id::parse(m, "motion").ok()?).cloned()
        });
        let read = read.flatten();
        match read {
            Some(Err(err)) => issues.push(document_issue(&rel, &err)),
            Some(Ok(_)) => {
                if !canonical {
                    issues.push(non_canonical(&rel));
                }
                let pid = pid.clone().expect("found above");
                if let Some(Err(e)) = builds.with(|s| crate::motion::resolve_in(s, &pid, m))
                    && e.code == Code::MotionUnresolved
                {
                    let message = format!(
                        "{}; fix it with `ryucad motion save {part} {m} --drives …`",
                        e.message
                    );
                    issues.push(issue("motion_unresolved", vec![rel.clone()], message));
                }
            }
            None => {}
        }
    }
}

/// A part's appearance: a file that doesn't read (or holds entries its
/// part's kind doesn't take) is `invalid_document`, one not written
/// canonically `non_canonical`, and each entry naming a solid, face or
/// occurrence the model no longer has `appearance_unresolved`, a warning
/// with no repair: renaming one would colour another entity. An
/// appearance never fails a rebuild.
fn diagnose_appearance(builds: &mut Builds, part: &str, issues: &mut Vec<Issue>) {
    use crate::doc::appearance::{APPEARANCE, AppearanceFile};
    let rel = format!("parts/{part}/{APPEARANCE}");
    let file = match read(builds.root, &rel) {
        Read::Missing => return,
        Read::Bad(i) => return issues.push(i),
        Read::Json(v, canonical) => match AppearanceFile::from_json(&v) {
            Ok(f) => {
                if !canonical {
                    issues.push(non_canonical(&rel));
                }
                f
            }
            Err(e) => return issues.push(document_issue(&rel, &e)),
        },
    };
    let Ok(id) = Id::parse(part, "part") else {
        return;
    };
    let found = builds.with(|s| {
        let p = s.project().parts.get(&id)?;
        let assembly = crate::part::part_kind(p) == crate::doc::files::PartKind::Assembly;
        Some(
            file.check_kind(assembly)
                .map(|()| crate::appearance::unresolved_entries(s, &mut Default::default(), &id)),
        )
    });
    let unresolved = match found.flatten() {
        Some(Ok(u)) => u,
        Some(Err(e)) => return issues.push(document_issue(&rel, &e)),
        None => return,
    };
    for w in unresolved {
        let mut message = w["message"].as_str().unwrap_or_default().to_owned();
        if let Some(by) = w["removed_by"].as_str() {
            message.push_str(&format!(" (feature {by} took it away)"));
        }
        message.push_str(&format!(
            "; clear it with `ryucad colour {part}{} --clear`",
            match w["pointer"].as_str().unwrap_or_default() {
                p if p.starts_with("/solids/")
                    || p.starts_with("/faces/")
                    || p.starts_with("/occurrences/") =>
                    format!("/{}", w["key"].as_str().unwrap_or_default()),
                _ => String::new(),
            }
        ));
        issues.push(issue("appearance_unresolved", vec![rel.clone()], message));
    }
}

/// A sketch whose stored positions don't hold, solved; `None` for any
/// other feature, and for a sketch that is current or can't be solved.
fn solved_sketch(id: &str, f: &Feature) -> Option<Feature> {
    let id = Id::parse(id, "feature").ok()?;
    // A sketch that reads other features is solved in its part.
    let s = f.sketch()?;
    let ctx = crate::sketch::Context::standalone(s)?.ok()?;
    let solved = crate::sketch::solve_in(&id, s, &ctx).ok()?;
    solved.stale.then_some(Feature::Sketch(solved.sketch))
}

/// The stale sketches of `part` that read other features, each with the
/// files of the features it reads, directly or not. Empty when the
/// project can't be loaded.
fn stale_in_part(builds: &mut Builds, part: &str) -> BTreeMap<String, Vec<String>> {
    let Some((p, r)) = builds.rebuilt(part) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (id, o) in &r.features {
        let Some(s) = o.as_ref().ok().and_then(|o| o.sketch()) else {
            continue;
        };
        if !s.stale || !s.sketch.reads_others() {
            continue;
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut todo = vec![id.clone()];
        while let Some(f) = todo.pop() {
            let Some(Ok(feature)) = p.features.get(&f) else {
                continue;
            };
            for i in crate::graph::inputs(feature) {
                // A solid key below an insert is read through the insert.
                let i = i.founder();
                if seen.insert(i.clone()) {
                    todo.push(i);
                }
            }
        }
        let files = seen
            .iter()
            .map(|i| format!("parts/{part}/features/{i}.json"))
            .collect();
        out.insert(id.to_string(), files);
    }
    out
}

/// A feature file as it would be with its sketch solved, read with the
/// project's unit and the part's parameters as they are now; a sketch that
/// reads other features, solved in its part.
fn solved_file(builds: &mut Builds, rel: &str) -> Option<Vec<u8>> {
    let root = builds.root;
    let unit = match read(root, MANIFEST) {
        Read::Json(v, _) => Manifest::from_json(&v).ok()?.default_unit,
        _ => Unit::Mm,
    };
    let env = match read(root, &format!("parts/{}/parameters.json", part_of(rel))) {
        Read::Missing => Env::empty(),
        Read::Json(v, _) => ParametersFile::from_json(&v).ok()?.env(),
        Read::Bad(_) => return None,
    };
    let Read::Json(v, _) = read(root, rel) else {
        return None;
    };
    let f = Feature::from_json(&v, unit, &env).ok()?;
    if f.sketch()
        .is_some_and(crate::doc::sketch::Sketch::reads_others)
    {
        let (_, r) = builds.rebuilt(part_of(rel))?;
        let s = r
            .output(&Id::parse(stem_of(rel), "feature").ok()?)?
            .sketch()?;
        return s
            .stale
            .then(|| canonical_bytes(&Feature::Sketch(s.sketch.clone()).to_json()));
    }
    Some(canonical_bytes(&solved_sketch(stem_of(rel), &f)?.to_json()))
}

/// A way to fix an issue: the exact file changes, and any parameters it
/// takes. Its ID names the issue, the action and the first file, plus a
/// short hash of the files involved, so a repair planned against files
/// that have since changed is refused.
#[derive(Clone, Debug, PartialEq)]
pub struct Repair {
    pub id: String,
    pub summary: String,
    pub changes: Vec<Change>,
    pub params: Vec<Param>,
}

/// One file written (with these bytes) or, with `None`, deleted; or, with
/// the path [`GIT_INSTALL`], the clone set up as `ryucad git install`
/// sets it up (its config and hooks are the clone's, not project files, so
/// this isn't logged or undone).
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    pub content: Option<Vec<u8>>,
}

/// The change that runs `ryucad git install` in the project's clone.
pub const GIT_INSTALL: &str = "ryucad git install";

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: &'static str,
    pub required: bool,
    pub about: &'static str,
}

impl Repair {
    pub(crate) fn to_json(&self) -> Value {
        let changes: Vec<Value> = self
            .changes
            .iter()
            .map(|c| match &c.content {
                _ if c.path == GIT_INSTALL => json!({"action": "git_install"}),
                Some(b) => json!({"path": c.path, "action": "write",
                                  "content": String::from_utf8_lossy(b)}),
                None => json!({"path": c.path, "action": "delete"}),
            })
            .collect();
        let params: Vec<Value> = self
            .params
            .iter()
            .map(|p| json!({"name": p.name, "required": p.required, "about": p.about}))
            .collect();
        json!({"id": self.id, "summary": self.summary, "changes": changes, "params": params})
    }

    /// The ID without its hash: the same repair, whatever the files hold.
    fn key(&self) -> &str {
        key(&self.id)
    }
}

fn key(id: &str) -> &str {
    id.split_once('@').map_or(id, |(k, _)| k)
}

/// What repairs may be given.
#[derive(Clone, Debug, Default)]
pub struct Params {
    /// For `missing_manifest`: the project's default unit (mm otherwise).
    pub unit: Option<Unit>,
    /// For `missing_part_index`: every feature, in order.
    pub order: Option<Vec<String>>,
}

impl Params {
    pub fn from_json(v: &serde_json::Map<String, Value>) -> Result<Params> {
        let mut p = Params::default();
        for (k, v) in v {
            match k.as_str() {
                "unit" => {
                    let u = v.as_str().and_then(Unit::parse).ok_or_else(|| {
                        Error::new(Code::InvalidParam, "unit is one of m, cm, mm, um, in, ft")
                    })?;
                    p.unit = Some(u);
                }
                "order" => {
                    let list: Vec<String> = match v {
                        Value::String(s) => s.split(',').map(|x| x.trim().to_owned()).collect(),
                        Value::Array(a) => a
                            .iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect(),
                        _ => Vec::new(),
                    };
                    p.order = Some(list);
                }
                _ => {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!("unknown repair parameter {k:?}; use unit or order"),
                    )
                    .with("param", k));
                }
            }
        }
        Ok(p)
    }
}

/// A short hash of the files an issue involves, as they are now.
pub(crate) fn basis(root: &Path, files: &[String]) -> String {
    let mut h = blake3::Hasher::new();
    for f in files {
        h.update(&(f.len() as u64).to_le_bytes());
        h.update(f.as_bytes());
        match fs::read(root.join(f)) {
            Ok(b) => {
                h.update(&(b.len() as u64).to_le_bytes());
                h.update(&b);
            }
            Err(_) => {
                h.update(&u64::MAX.to_le_bytes());
            }
        }
    }
    h.finalize().to_hex()[..8].to_owned()
}

/// [`basis`] of the files as `files` holds them (the working files as a
/// session last read them, or a merge's in memory): the same hash, so a
/// repair planned from either has the same ID.
pub(crate) fn basis_of(files: &crate::activity::Files, paths: &[String]) -> String {
    let mut h = blake3::Hasher::new();
    for f in paths {
        h.update(&(f.len() as u64).to_le_bytes());
        h.update(f.as_bytes());
        match files.get(f) {
            Some(b) => {
                h.update(&(b.len() as u64).to_le_bytes());
                h.update(b);
            }
            None => {
                h.update(&u64::MAX.to_le_bytes());
            }
        }
    }
    h.finalize().to_hex()[..8].to_owned()
}

pub(crate) fn canonical_bytes(v: &Value) -> Vec<u8> {
    canonical::to_string(v).into_bytes()
}

/// `parts/<part>/part.json`, if it can be read.
fn listed(root: &Path, part: &str) -> Option<PartFile> {
    match read(root, &format!("parts/{part}/part.json")) {
        Read::Json(v, _) => PartFile::from_json(&v).ok(),
        _ => None,
    }
}

/// The valid feature IDs with files in a part, sorted.
fn feature_files(root: &Path, part: &str) -> Vec<String> {
    names(&root.join(format!("parts/{part}/features")))
        .into_iter()
        .filter_map(|(n, d)| (!d).then_some(n.strip_suffix(".json")?.to_owned()))
        .filter(|s| Id::parse(s, "feature").is_ok())
        .collect()
}

/// `list` listing `features` instead: its kind and item numbers kept.
fn index_with(list: &PartFile, features: &[String]) -> Result<Vec<u8>> {
    let features = features
        .iter()
        .map(|f| Id::parse(f, "feature"))
        .collect::<Result<Vec<_>>>()?;
    Ok(canonical_bytes(
        &PartFile {
            features,
            ..list.clone()
        }
        .to_json(),
    ))
}

/// `parts/<part>/...` → `<part>`.
fn part_of(rel: &str) -> &str {
    rel.split('/').nth(1).unwrap_or("")
}

/// `.../<stem>.json` → `<stem>`.
fn stem_of(rel: &str) -> &str {
    rel.rsplit('/')
        .next()
        .and_then(|n| n.strip_suffix(".json"))
        .unwrap_or("")
}

/// The repairs for an issue, planned against the files as they are.
fn plan(
    builds: &mut Builds,
    i: &Issue,
    repo: Option<&Repo>,
    params: &Params,
) -> Result<Vec<Repair>> {
    let root = builds.root;
    // What `ryucad git install` sets up in the clone (the drivers, renames
    // off, the hooks), except a hooks folder the user chose, which ryucad
    // never writes to.
    let installs = match i.code {
        "git_drivers_missing" => Some("drivers"),
        "git_hook_missing" if !i.message.starts_with("core.hooksPath") => Some(
            crate::drivers::HOOKS
                .into_iter()
                .find(|h| i.message.contains(&format!(" no {h} hook ")))
                .unwrap_or("hooks"),
        ),
        _ => None,
    };
    if let Some(what) = installs {
        return Ok(vec![Repair {
            id: format!("{}:install:{what}", i.code),
            summary: "set this clone up for ryucad as `ryucad git install` does: the merge and diff drivers, merge.renames=false and the merge hooks (Git's config and hooks, not project files: not undoable)".to_owned(),
            changes: vec![Change {
                path: GIT_INSTALL.to_owned(),
                content: None,
            }],
            params: Vec::new(),
        }]);
    }
    let Some(first) = i.files.first() else {
        return Ok(Vec::new());
    };
    let b = basis(root, &i.files);
    let id = |action: &str| format!("{}:{action}:{first}@{b}", i.code);
    let write = |path: &str, content: Vec<u8>| Change {
        path: path.to_owned(),
        content: Some(content),
    };
    let delete = |path: &str| Change {
        path: path.to_owned(),
        content: None,
    };
    let head = |rel: &str| -> Result<Option<Vec<u8>>> {
        match repo {
            Some(r) => r.head_file(rel),
            None => Ok(None),
        }
    };
    let mut out = Vec::new();
    match i.code {
        "gitattributes_missing" => {
            let path = root.join(first);
            let text = fs::read_to_string(&path).unwrap_or_default();
            out.push(Repair {
                id: id("write"),
                summary: format!("add ryucad's lines to {first}, keeping the rest"),
                changes: vec![write(
                    first,
                    crate::drivers::with_lines_for(&text, crate::drivers::has_imports(root))
                        .into_bytes(),
                )],
                params: Vec::new(),
            });
        }
        "missing_manifest" => {
            let unit = params.unit.unwrap_or(Unit::Mm);
            out.push(Repair {
                id: id("recreate"),
                summary: format!(
                    "write a new {MANIFEST} (files keep their units, so no geometry changes)"
                ),
                changes: vec![write(
                    MANIFEST,
                    canonical_bytes(&Manifest::new(unit).to_json()),
                )],
                params: vec![Param {
                    name: "unit",
                    required: false,
                    about: "the default unit for bare numbers (mm)",
                }],
            });
        }
        "project_id_missing" => {
            if let Read::Json(v, _) = read(root, MANIFEST)
                && let Ok(m) = Manifest::from_json(&v)
            {
                let (project, whence) = match recorded_project(root) {
                    Some(p) => (p, "the one its release records name"),
                    None => (derived_project(root, &i.files), "a new one"),
                };
                let m = Manifest {
                    project: Some(project),
                    ..m
                };
                out.push(Repair {
                    id: id("write"),
                    summary: format!("give the project its ID in {MANIFEST}: {whence}"),
                    changes: vec![write(MANIFEST, canonical_bytes(&m.to_json()))],
                    params: Vec::new(),
                });
            }
        }
        "missing_part_index" => {
            let part = part_of(first);
            let files = feature_files(root, part);
            let committed = head(first)?
                .and_then(|b| canonical::parse(std::str::from_utf8(&b).ok()?).ok())
                .and_then(|v| PartFile::from_json(&v).ok());
            // An assembly comes back as one: as the last commit says, else
            // when every feature file is an instance, a mate or an
            // instance pattern.
            let instances = !files.is_empty()
                && files.iter().all(|f| {
                    matches!(read(root, &format!("parts/{part}/features/{f}.json")),
                        Read::Json(v, _) if matches!(v["type"].as_str(),
                            Some("instance" | "mate" | "instance_pattern")))
                });
            let kind = match &committed {
                Some(p) => p.kind,
                None if instances => PartKind::Assembly,
                None => PartKind::Part,
            };
            // The last commit's item numbers come back with its list.
            let base = PartFile {
                kind,
                items: committed
                    .as_ref()
                    .filter(|p| p.kind == kind)
                    .map(|p| p.items.clone())
                    .unwrap_or_default(),
                ..PartFile::default()
            };
            let committed: Vec<String> = committed
                .map(|p| p.features.iter().map(|f| f.to_string()).collect())
                .unwrap_or_default();
            let mut order: Vec<String> = committed
                .into_iter()
                .filter(|f| files.contains(f))
                .collect();
            let rest: Vec<String> = files
                .iter()
                .filter(|f| !order.contains(f))
                .cloned()
                .collect();
            let known = rest.is_empty() || files.len() == 1;
            order.extend(rest);
            if let Some(given) = &params.order {
                order = given.clone();
            }
            out.push(Repair {
                id: id("recreate"),
                summary: if known {
                    format!("write {first} listing the {} feature file(s)", files.len())
                } else {
                    format!("write {first}; the feature order can't be recovered, so give it as order=a,b,…")
                },
                changes: vec![write(first, index_with(&base, &order)?)],
                params: vec![Param {
                    name: "order",
                    required: !known,
                    about: "every feature ID, comma separated, in order",
                }],
            });
        }
        "listed_feature_missing" => {
            let (part, fid) = (part_of(first), stem_of(first));
            if let Some(list) = listed(root, part) {
                let kept: Vec<String> = list
                    .features
                    .iter()
                    .filter(|f| f.as_str() != fid)
                    .map(|f| f.to_string())
                    .collect();
                out.push(Repair {
                    id: id("remove"),
                    summary: format!("take {fid} out of parts/{part}/part.json"),
                    changes: vec![write(&i.files[1], index_with(&list, &kept)?)],
                    params: Vec::new(),
                });
            }
            if let Some(bytes) = head(first)? {
                out.push(Repair {
                    id: id("restore"),
                    summary: format!("restore {first} as the last commit has it"),
                    changes: vec![write(first, bytes)],
                    params: Vec::new(),
                });
            }
        }
        "import_file_changed" => {
            let path = i.files.last().expect("the imported file");
            // A PCBA document follows its own by occurrence (ryueda 9.B).
            let writes = match crate::doc::import::import_kind(path) {
                Some(crate::doc::import::ImportKind::Pcba) => {
                    crate::pcba::update::update_in_place(root, path)?
                }
                _ => crate::import::update_in_place(root, path)?,
            };
            if let Some(writes) = writes {
                let changes = writes
                    .into_iter()
                    .map(|(path, content)| Change { path, content })
                    .collect();
                out.push(Repair {
                    id: id("import_update"),
                    summary: format!(
                        "take {path} as it is now, as `import --update` would: its import features read its BLAKE3, and the parts and instances made of it follow its products and usages"
                    ),
                    changes,
                    params: Vec::new(),
                });
            }
        }
        "import_misplaced" => {
            let assembly = part_of(first);
            let writes = Project::load(root)
                .map(|p| placed_writes(&crate::import::misplaced(&p), assembly))
                .unwrap_or_default();
            if !writes.is_empty() {
                out.push(Repair {
                    id: id("place"),
                    summary: format!(
                        "write parts/{assembly}'s fixed imported instances at the poses their files place them, as `import --update` with the same bytes would"
                    ),
                    changes: writes.into_iter().map(|(rel, b)| write(&rel, b)).collect(),
                    params: Vec::new(),
                });
            }
        }
        "dependency_unlocked" | "lock_unused" => {
            // From what was fetched, offline; a label not fetched needs the
            // network, so no repair.
            let lock = builds.with(|s| {
                let p = s.project().clone();
                crate::deps::relock(s, &p).ok()
            });
            let lock = lock.flatten();
            if let Some(lock) = lock {
                let change = if lock.is_empty() {
                    delete(first)
                } else {
                    write(first, canonical_bytes(&lock.to_json()))
                };
                out.push(Repair {
                    id: id("deps_lock"),
                    summary: format!(
                        "write {first} again from what was fetched: every label the assemblies reach, each held one keeping its commit"
                    ),
                    changes: vec![change],
                    params: Vec::new(),
                });
            }
        }
        "font_file_changed" => {
            let path = i.files.last().expect("the font file");
            if let Some(bytes) = font_bytes(root, path) {
                let now = blake3::hash(&bytes).to_hex().to_string();
                let mut changes = Vec::new();
                for rel in &i.files[..i.files.len() - 1] {
                    let Read::Json(mut v, _) = read(root, rel) else {
                        continue;
                    };
                    if let Some(es) = v.get_mut("entities").and_then(Value::as_object_mut) {
                        for e in es.values_mut() {
                            if e["type"] == "text" && e["font"]["file"] == path.as_str() {
                                e["font"]["blake3"] = json!(now);
                            }
                        }
                    }
                    changes.push(write(rel, canonical_bytes(&v)));
                }
                out.push(Repair {
                    id: id("rehash"),
                    summary: format!(
                        "take {path} as it is now: every text set in it records its new BLAKE3"
                    ),
                    changes,
                    params: Vec::new(),
                });
            }
        }
        "import_unused" => out.push(Repair {
            id: id("delete"),
            summary: format!("delete {first}, which nothing reads (Git's history keeps it)"),
            changes: vec![delete(first)],
            params: Vec::new(),
        }),
        "orphan_feature" => {
            let (part, fid) = (part_of(first), stem_of(first));
            if let Some(list) = listed(root, part) {
                let mut all: Vec<String> = list.features.iter().map(|f| f.to_string()).collect();
                all.push(fid.to_owned());
                out.push(Repair {
                    id: id("adopt"),
                    summary: format!("list {fid} last in parts/{part}/part.json"),
                    changes: vec![write(&i.files[1], index_with(&list, &all)?)],
                    params: Vec::new(),
                });
            }
            out.push(Repair {
                id: id("delete"),
                summary: format!("delete {first}"),
                changes: vec![delete(first)],
                params: Vec::new(),
            });
        }
        "invalid_json" | "invalid_document" => {
            let current = fs::read(root.join(first)).ok();
            let good = head(first)?.filter(|b| {
                Some(b) != current.as_ref()
                    && std::str::from_utf8(b).is_ok_and(|t| canonical::parse(t).is_ok())
            });
            if let Some(bytes) = good {
                out.push(Repair {
                    id: id("restore"),
                    summary: format!("restore {first} as the last commit has it"),
                    changes: vec![write(first, bytes)],
                    params: Vec::new(),
                });
            }
        }
        "sync_conflict_copy" => {
            let (copy, original) = (first, &i.files[1]);
            out.push(Repair {
                id: id("keep-original"),
                summary: format!("delete the copy {copy}"),
                changes: vec![delete(copy)],
                params: Vec::new(),
            });
            if let Ok(bytes) = fs::read(root.join(copy)) {
                out.push(Repair {
                    id: id("use-copy"),
                    summary: format!("replace {original} with {copy}, then delete the copy"),
                    changes: vec![write(original, bytes), delete(copy)],
                    params: Vec::new(),
                });
            }
        }
        "insert_behind" => {
            let (pid, fid) = i.details["insert"]
                .as_str()
                .and_then(|s| s.split_once('/'))
                .unwrap_or_default();
            let ask = crate::insert::Update {
                part: pid,
                feature: fid,
                to: None,
                dry_run: true,
            };
            let moved = builds.with(|s| {
                let v = crate::insert::update(s, ask, None).ok()?;
                let bytes = crate::insert::moved_bytes(s, pid, fid, &v["to"])?;
                Some((v, bytes))
            });
            if let Some((v, bytes)) = moved.flatten() {
                out.push(Repair {
                    id: id("insert_update"),
                    summary: format!(
                        "pin {pid}/{fid} to label {}",
                        v["to"]["label"].as_str().unwrap_or_default()
                    ),
                    changes: vec![write(first, bytes)],
                    params: Vec::new(),
                });
            }
        }
        "assembly_stale" => {
            let writes = builds.with(|s| stale_assembly(s, part_of(first)));
            if let Some(writes) = writes.flatten() {
                out.push(Repair {
                    id: id("solve"),
                    summary: format!("write the poses parts/{}'s mates solve to", part_of(first)),
                    changes: writes.into_iter().map(|(rel, b)| write(&rel, b)).collect(),
                    params: Vec::new(),
                });
            }
        }
        "sketch_stale" => {
            if let Some(bytes) = solved_file(builds, first) {
                out.push(Repair {
                    id: id("solve"),
                    summary: format!("write {first} with its positions solved"),
                    changes: vec![write(first, bytes)],
                    params: Vec::new(),
                });
            }
        }
        "bom_item_missing" | "bom_item_duplicate" | "bom_item_unused" => {
            use ryupdm::items;
            let part = part_of(first);
            let placed = Id::parse(part, "part").ok().and_then(|pid| {
                let project = Project::load(root).ok()?;
                Some(items::placed(project.parts.get(&pid)?))
            });
            if let (Some(list), Some(placed)) = (listed(root, part), placed) {
                let (action, numbers, summary) = match i.code {
                    "bom_item_missing" => (
                        "assign_items",
                        items::with_missing(&list.items, &placed),
                        format!(
                            "give each part parts/{part} places without an item number the next one, in list order"
                        ),
                    ),
                    "bom_item_duplicate" => (
                        "renumber_items",
                        items::deduplicated(&list.items, &placed),
                        format!(
                            "give each later part sharing an item number in parts/{part} the next one, in list order"
                        ),
                    ),
                    _ => (
                        "remove",
                        items::without_unused(&list.items, &placed),
                        format!(
                            "take the item numbers of parts parts/{part} no longer places out of {first}"
                        ),
                    ),
                };
                out.push(Repair {
                    id: id(action),
                    summary,
                    changes: vec![write(
                        first,
                        canonical_bytes(
                            &PartFile {
                                items: numbers,
                                ..list
                            }
                            .to_json(),
                        ),
                    )],
                    params: Vec::new(),
                });
            }
        }
        "non_canonical" => {
            if let Read::Json(v, _) = read(root, first) {
                out.push(Repair {
                    id: id("rewrite"),
                    summary: format!("rewrite {first} in canonical form"),
                    changes: vec![write(first, canonical_bytes(&v))],
                    params: Vec::new(),
                });
            }
        }
        _ => {}
    }
    Ok(out)
}

/// Every issue with its repairs.
fn planned(builds: &mut Builds, params: &Params) -> Result<Vec<(Issue, Vec<Repair>)>> {
    let repo = Repo::open(builds.root)?;
    diagnose_in(builds)
        .into_iter()
        .map(|i| {
            let r = plan(builds, &i, repo.as_ref(), params)?;
            Ok((i, r))
        })
        .collect()
}

fn summary(issues: &[(Issue, Vec<Repair>)]) -> Value {
    let errors = issues.iter().filter(|(i, _)| i.severity == "error").count();
    let list: Vec<Value> = issues
        .iter()
        .map(|(i, r)| {
            let mut v = i.to_json();
            v["repairs"] = json!(r.iter().map(Repair::to_json).collect::<Vec<_>>());
            v
        })
        .collect();
    json!({
        "healthy": issues.is_empty(),
        "errors": errors,
        "warnings": issues.len() - errors,
        "issues": list,
    })
}

/// `doctor`: every issue and how to repair it. Writes nothing.
pub fn report(root: &Path) -> Result<Value> {
    report_in(&mut Builds::cold(root))
}

/// `doctor`, rebuilding through `builds` (a daemon's: its session).
pub(crate) fn report_in(builds: &mut Builds) -> Result<Value> {
    Ok(summary(&planned(builds, &Params::default())?))
}

/// How often [`aside`] starts again before the request takes the lock for
/// the whole of it: a project that is written all the time still gets its
/// answer.
const TRIES: usize = 3;

/// `doctor`'s answer from a daemon's session, taken through `reach` for one
/// look at a time so that other requests are answered in between (#2824).
/// It is what the project was in one state: the session is asked at every
/// look, and after the last file is read, whether anything changed since
/// the first, and if so it starts again, up to [`TRIES`] times. `None`
/// when it never saw one state from end to end, was cancelled, or there is
/// no session: the request then answers under the lock.
pub(crate) fn aside(reach: &ryu_session::Reach<Session>, job: &Job) -> Option<Result<Value>> {
    for _ in 0..TRIES {
        let mut began = None;
        reach(true, &mut |slot| {
            began = slot.as_ref().map(|s| (s.root().to_owned(), s.mark()));
        });
        let (root, seen) = began?;
        let mut builds = Builds::cold(&root);
        builds.job = job.clone();
        builds.shared = Some(reach);
        builds.seen = seen;
        let found = report_in(&mut builds);
        if job.is_cancelled() {
            return None;
        }
        if builds.moved {
            continue;
        }
        let mut same = false;
        reach(true, &mut |slot| {
            same = slot.as_ref().is_some_and(|s| s.mark() == seen);
        });
        if same {
            return Some(found);
        }
    }
    None
}

/// `doctor.repair`: applies the named repairs, in order. Every one must be
/// in a fresh diagnosis with the same hash, or nothing is done
/// (`repair_conflict`); a repair that an earlier one made unnecessary is
/// skipped.
pub fn repair(root: &Path, ids: &[String], params: &Params) -> Result<Value> {
    repair_with(root, ids, params, None)
}

/// [`repair`], reading other projects' releases from `deps` (a daemon's
/// own dependency cache) rather than the machine's.
pub fn repair_with(
    root: &Path,
    ids: &[String],
    params: &Params,
    deps: Option<ryupdm::deps::Cache>,
) -> Result<Value> {
    let now = planned(&mut Builds::cold(root).reading(deps.clone()), params)?;
    let all: Vec<&Repair> = now.iter().flat_map(|(_, r)| r).collect();
    for id in ids {
        let Some(r) = all.iter().find(|r| r.id == *id) else {
            return Err(Error::new(
                Code::RepairConflict,
                format!("no repair {id} now: the files changed, or it was never offered; run doctor again"),
            )
            .with("repair", id));
        };
        if let Some(p) = r
            .params
            .iter()
            .find(|p| p.required && p.name == "order" && params.order.is_none())
        {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{id} needs the parameter {}: {}", p.name, p.about),
            )
            .with("repair", id));
        }
        if r.id.starts_with("missing_part_index:")
            && let Some(order) = &params.order
        {
            let mut given = order.clone();
            given.sort();
            if given != feature_files(root, part_of(&r.changes[0].path)) {
                return Err(Error::new(
                    Code::InvalidParam,
                    "order must list every feature file of the part exactly once",
                )
                .with("repair", id));
            }
        }
    }
    let (mut applied, mut skipped, mut changes) = (Vec::new(), Vec::new(), Vec::new());
    for id in ids {
        // Planned again: an earlier repair may have changed shared files.
        // Earlier repairs changed the files: rebuild from them.
        let fresh = planned(&mut Builds::cold(root).reading(deps.clone()), params)?;
        let found = fresh
            .iter()
            .flat_map(|(_, r)| r)
            .find(|r| r.key() == key(id))
            .cloned();
        let Some(r) = found else {
            skipped.push(id.clone());
            continue;
        };
        let files = r.changes.iter().filter(|c| c.path != GIT_INSTALL);
        crate::doc::source::plan_writes(files.map(|c| root.join(&c.path)));
        for c in &r.changes {
            if c.path == GIT_INSTALL {
                let g = crate::drivers::install(root, true)?;
                let mut change = json!({"change": "git_install"});
                // #920: a binary inside a checkout of the clone installs nothing.
                if let Some(why) = g.get("skipped") {
                    change["skipped"] = why.clone();
                    change["warning"] = g["warning"].clone();
                }
                changes.push(change);
                continue;
            }
            let path = root.join(&c.path);
            match &c.content {
                Some(bytes) => {
                    write_atomic(&path, bytes)?;
                    changes.push(json!({"path": c.path, "change": "written"}));
                }
                None => {
                    crate::doc::project::remove_file(root, &path)?;
                    changes.push(json!({"path": c.path, "change": "deleted"}));
                }
            }
        }
        applied.push(id.clone());
    }
    Ok(json!({
        "applied": applied,
        "skipped": skipped,
        "changes": changes,
        "report": report(root)?,
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A session as a daemon's requests share it: [`aside`]'s looks, with
    /// `between` run on it before look `n` (from 0), as another request
    /// answered meanwhile would be.
    fn looked_at(
        slot: Option<Session>,
        mut between: impl FnMut(usize, &mut Session),
    ) -> (Option<Result<Value>>, usize) {
        let held = std::cell::RefCell::new((slot, 0, &mut between));
        let reach = |settled: bool, look: &mut dyn FnMut(&mut Option<Session>)| {
            let (slot, n, between) = &mut *held.borrow_mut();
            if let Some(s) = slot {
                between(*n, s);
                if settled {
                    s.refresh().unwrap();
                }
            }
            *n += 1;
            look(slot);
        };
        let found = aside(&reach, &Job::default());
        (found, held.into_inner().1)
    }

    /// [`super::report`], and that a daemon's doctor, which lets other
    /// requests in between its looks, says the same of every project these
    /// tests make (#2824).
    fn report(root: &Path) -> Result<Value> {
        let cold = super::report(root);
        if let Ok(s) = Session::open(root) {
            let (found, _) = looked_at(Some(s), |_, _| ());
            assert_eq!(found.expect("nothing changed"), cold);
        }
        cold
    }

    fn diagnose(root: &Path) -> Vec<Issue> {
        let _ = report(root);
        super::diagnose(root)
    }

    /// A project whose one issue is found among the first (`before`), and
    /// an edit that mends it and makes one found among the last: an answer
    /// with both, or with neither, mixes two states.
    fn swaps() -> (tempfile::TempDir, impl Fn(&Path)) {
        let dir = healthy();
        let a = "parts/p/features/a.json";
        let good = fs::read_to_string(dir.path().join(a)).unwrap();
        w(dir.path(), a, &good.replace('\n', "\r\n"));
        (dir, move |root: &Path| {
            w(root, a, &good);
            w(root, "materials.json", "{");
        })
    }

    const BEFORE: &str = "parts/p/features/a.json";
    const AFTER: &str = "materials.json";

    fn named(v: &Value) -> Vec<&str> {
        let list = v["issues"].as_array().unwrap().iter();
        list.map(|i| i["files"][0].as_str().unwrap()).collect()
    }

    /// #2824: whenever an edit comes, by a request or behind the daemon's
    /// back, doctor says what one state of the project is.
    #[test]
    fn an_edit_during_doctor_is_never_half_seen() {
        let (dir, _) = swaps();
        let open = |r: &Path| Some(Session::open(r).unwrap());
        let (found, looks) = looked_at(open(dir.path()), |_, _| ());
        assert_eq!(named(&found.unwrap().unwrap()), [BEFORE]);
        assert!(looks > 5, "{looks}");
        for by_request in [true, false] {
            for at in 0..looks {
                let (dir, edit) = swaps();
                let (found, took) = looked_at(open(dir.path()), |n, s| {
                    if n == at {
                        edit(dir.path());
                        if by_request {
                            s.note_write();
                            s.refresh().unwrap();
                        }
                    }
                });
                let found = found.expect("one edit").unwrap();
                assert_eq!(named(&found), [AFTER], "at {at}, {by_request}");
                assert_eq!(found, super::report(dir.path()).unwrap());
                // It starts again at the next look, not after the rest: an
                // edit it is told of costs at most the looks so far.
                let most = if by_request { at + 1 } else { looks };
                assert!(took <= most + looks, "at {at}: {took} looks");
            }
        }
    }

    /// A request that writes what the session doesn't track (Git's index,
    /// say) is a change too.
    #[test]
    fn a_write_the_files_dont_show_starts_doctor_again() {
        let (dir, _) = swaps();
        let open = || Some(Session::open(dir.path()).unwrap());
        let (_, looks) = looked_at(open(), |_, _| ());
        let (found, took) = looked_at(open(), |n, s| {
            if n == looks - 1 {
                s.note_write();
            }
        });
        assert!(found.is_some());
        assert_eq!(took, 2 * looks);
    }

    /// A project written all the time still gets its answer: after
    /// [`TRIES`] starts the request goes on under the lock. So does one
    /// whose session is gone.
    #[test]
    fn doctor_starts_again_so_many_times_and_no_more() {
        let (dir, _) = swaps();
        let open = || Some(Session::open(dir.path()).unwrap());
        let (found, took) = looked_at(open(), |_, s| s.note_write());
        assert!(found.is_none());
        // The first look of each try, and the one that finds it out.
        assert_eq!(took, 2 * TRIES);
        // Quiet for the last of them, and it has its answer.
        let (found, _) = looked_at(open(), |n, s| {
            if n < 2 * (TRIES - 1) {
                s.note_write();
            }
        });
        assert_eq!(named(&found.unwrap().unwrap()), [BEFORE]);
        assert!(looked_at(None, |_, _| ()).0.is_none());
    }

    /// A cancel stops it where it is, and leaves the answer to the request.
    #[test]
    fn a_cancelled_doctor_stops_looking() {
        let (dir, _) = swaps();
        let held = std::cell::RefCell::new(Some(Session::open(dir.path()).unwrap()));
        let looks = std::cell::Cell::new(0);
        let reach = |_: bool, look: &mut dyn FnMut(&mut Option<Session>)| {
            looks.set(looks.get() + 1);
            look(&mut held.borrow_mut());
        };
        assert!(aside(&reach, &Job::cancelled_at(1)).is_none());
        assert!(looks.get() < 8, "{}", looks.get());
        // The session is left with no job.
        assert!(held.borrow().as_ref().unwrap().job().check().is_ok());
    }

    #[test]
    fn a_reference_that_follows_a_split_face_is_a_warning() {
        use crate::testing::call;
        use serde_json::json;
        let (dir, mut s, body) = crate::sketch::tests::with_box();
        let top = format!(
            "p/b/{}",
            crate::sketch::tests::face_along(&body, [0.0, 0.0, 1.0])
        );
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "c", "operation": "cut",
                   "params": {"x": 1, "y": 20, "z": 20},
                   "placement": {"origin": [9.5, -5, -5]}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "t", "face": top}),
        )
        .unwrap();
        let found: Vec<Issue> = diagnose(dir.path())
            .into_iter()
            .filter(|i| i.code == "reference_followed")
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, "warning");
        assert_eq!(found[0].files, ["parts/p/features/t.json"]);
        assert!(
            found[0].message.contains("split or merged by c"),
            "{}",
            found[0].message
        );
    }

    #[test]
    fn saved_measurements_that_dont_read_are_reported() {
        let (dir, _s) = crate::testing::fresh();
        let root = dir.path();
        let m = root.join("measures");
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(
            m.join("cccccccccc.json"),
            b"{\"kind\": \"ryucad.measure\"}\n",
        )
        .unwrap();
        std::fs::write(m.join("notes.txt"), b"hi").unwrap();
        let issues = diagnose(root);
        let of = |code: &str| -> Vec<String> {
            issues
                .iter()
                .filter(|i| i.code == code)
                .flat_map(|i| i.files.clone())
                .collect()
        };
        assert!(
            of("invalid_document").contains(&"measures/cccccccccc.json".to_owned()),
            "{issues:?}"
        );
        assert!(
            of("unknown_file").contains(&"measures/notes.txt".to_owned()),
            "{issues:?}"
        );
    }

    #[test]
    fn annotations_that_dont_read_are_reported() {
        let (dir, _s) = crate::testing::fresh();
        let root = dir.path();
        let a = root.join("annotations");
        std::fs::create_dir_all(&a).unwrap();
        let good = crate::annotation::tests::comment("aaaaaaaaaa", vec![]);
        crate::doc::project::write_json(&a.join("aaaaaaaaaa.json"), &good.to_json()).unwrap();
        // Readable, but not canonical.
        std::fs::write(
            a.join("bbbbbbbbbb.json"),
            serde_json::to_string_pretty(
                &crate::annotation::tests::comment("bbbbbbbbbb", vec![]).to_json(),
            )
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            a.join("cccccccccc.json"),
            b"{\"kind\": \"ryucad.annotation\"}\n",
        )
        .unwrap();
        std::fs::write(a.join("notes.txt"), b"hi").unwrap();
        let mut marked = good.to_json();
        marked["id"] = json!("dddddddddd");
        marked["format"] = json!(2);
        marked["marks"] = json!({"part": "p", "list": [{"kind": "cloud"}]});
        crate::doc::project::write_json(&a.join("dddddddddd.json"), &marked).unwrap();
        let issues = diagnose(root);
        let of = |code: &str| -> Vec<String> {
            issues
                .iter()
                .filter(|i| i.code == code)
                .flat_map(|i| i.files.clone())
                .collect()
        };
        assert_eq!(of("non_canonical"), ["annotations/bbbbbbbbbb.json"]);
        assert_eq!(
            of("invalid_document"),
            ["annotations/cccccccccc.json", "annotations/dddddddddd.json"]
        );
        assert_eq!(of("unknown_file"), ["annotations/notes.txt"]);
    }

    /// 35.F: doctor reads format 3 as it reads 1 and 2; a format-3 file
    /// without its type, or a mark without what would confirm it, is
    /// `invalid_document`.
    #[test]
    fn marks_that_dont_read_are_reported() {
        let (dir, _s) = crate::testing::fresh();
        let root = dir.path();
        let a = root.join("annotations");
        std::fs::create_dir_all(&a).unwrap();
        let mut good = crate::annotation::tests::comment("aaaaaaaaaa", vec![]);
        good.assumption = Some(crate::doc::annotation::Assumption {
            confirm: "the drawing".into(),
            trail: vec![],
        });
        crate::doc::project::write_json(&a.join("aaaaaaaaaa.json"), &good.to_json()).unwrap();
        for (id, key) in [("bbbbbbbbbb", "type"), ("cccccccccc", "confirm")] {
            let mut v = good.to_json();
            v["id"] = json!(id);
            v.as_object_mut().unwrap().remove(key);
            crate::doc::project::write_json(&a.join(format!("{id}.json")), &v).unwrap();
        }
        let issues = diagnose(root);
        let bad: Vec<(Vec<String>, String)> = issues
            .iter()
            .filter(|i| i.code == "invalid_document")
            .map(|i| (i.files.clone(), i.message.clone()))
            .collect();
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert_eq!(bad[0].0, ["annotations/bbbbbbbbbb.json"]);
        assert!(bad[0].1.contains("type \"assumption\""), "{bad:?}");
        assert_eq!(bad[1].0, ["annotations/cccccccccc.json"]);
        assert!(bad[1].1.contains("what would confirm the mark"), "{bad:?}");
    }

    #[test]
    fn a_drawing_lint_file_that_doesnt_read_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        crate::server::init(root, None).unwrap();
        std::fs::write(
            root.join("drawing_lint.json"),
            b"{\"format\": 1, \"kind\": \"ryucad.drawing_lint\", \"weights\": {\"dwg_nope\": 1}}\n",
        )
        .unwrap();
        let issues = diagnose(root);
        let bad: Vec<&Issue> = issues
            .iter()
            .filter(|i| i.code == "invalid_document")
            .collect();
        assert_eq!(bad.len(), 1, "{issues:?}");
        assert_eq!(bad[0].files, ["drawing_lint.json"]);
    }

    #[test]
    fn a_hole_standards_table_that_restates_a_built_in_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        crate::server::init(root, None).unwrap();
        let mut v = crate::doc::fixtures::house_standards();
        v["threads"]["iso_metric"]["M6"]["pitch"] = json!("1 mm");
        std::fs::write(
            root.join("hole_standards.json"),
            crate::doc::canonical::to_string(&v),
        )
        .unwrap();
        let issues = diagnose(root);
        let i = issues
            .iter()
            .find(|i| i.files == ["hole_standards.json"])
            .unwrap();
        assert_eq!(i.code, "invalid_document");
        assert_eq!(i.details["reason"], "shadows_builtin");
        std::fs::write(
            root.join("hole_standards.json"),
            "{\"kind\": \"ryucad.hole_standards\",\"format\":1}",
        )
        .unwrap();
        assert!(diagnose(root).iter().any(|i| i.code == "non_canonical"));
    }

    #[test]
    fn a_noted_hole_standards_table_is_clean_and_a_format_1_one_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        crate::server::init(root, None).unwrap();
        let mut v = crate::doc::fixtures::noted_standards();
        let write = |v: &Value| {
            std::fs::write(
                root.join("hole_standards.json"),
                crate::doc::canonical::to_string(v),
            )
            .unwrap()
        };
        write(&v);
        assert!(
            !diagnose(root)
                .iter()
                .any(|i| i.files == ["hole_standards.json"])
        );
        v["format"] = json!(1);
        write(&v);
        let issues = diagnose(root);
        let i = issues
            .iter()
            .find(|i| i.files == ["hole_standards.json"])
            .unwrap();
        assert_eq!(i.details["reason"], "note_needs_format_2");
    }

    #[test]
    fn drawings_and_templates_that_dont_read_are_reported() {
        use crate::doc::drawing::{DrawingFile, Size};
        let (dir, mut s) = crate::testing::fresh();
        crate::testing::call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        let root = dir.path();
        let d = root.join("parts/p/drawings");
        std::fs::create_dir_all(&d).unwrap();
        let good = DrawingFile::new("Plate", Size::AnsiB).to_json();
        crate::doc::project::write_json(&d.join("main.json"), &good).unwrap();
        std::fs::write(
            d.join("loose.json"),
            serde_json::to_string_pretty(&good).unwrap(),
        )
        .unwrap();
        std::fs::write(d.join("bad.json"), b"{\"kind\": \"ryucad.drawing\"}\n").unwrap();
        std::fs::write(d.join("notes.txt"), b"hi").unwrap();
        let t = root.join("templates");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(
            t.join("ours.json"),
            b"{\"kind\": \"ryucad.drawing_template\"}\n",
        )
        .unwrap();
        std::fs::write(t.join("logo.png"), b"").unwrap();
        let issues = diagnose(root);
        let of = |code: &str| -> Vec<String> {
            let mut v: Vec<String> = issues
                .iter()
                .filter(|i| i.code == code)
                .flat_map(|i| i.files.clone())
                .collect();
            v.sort();
            v
        };
        assert_eq!(of("non_canonical"), ["parts/p/drawings/loose.json"]);
        assert_eq!(
            of("invalid_document"),
            ["parts/p/drawings/bad.json", "templates/ours.json"]
        );
        assert_eq!(
            of("unknown_file"),
            ["parts/p/drawings/notes.txt", "templates/logo.png"]
        );
    }

    #[test]
    fn a_basis_is_the_same_from_the_disk_or_from_files() {
        let (dir, s) = crate::testing::fresh();
        let root = dir.path();
        let paths = vec![MANIFEST.to_owned(), "parts/gone/part.json".to_owned()];
        assert_eq!(basis(root, &paths), basis_of(&s.files(), &paths));
        let mut other = s.snapshot();
        other.insert("parts/gone/part.json".into(), b"{}".to_vec().into());
        assert_ne!(basis(root, &paths), basis_of(&other, &paths));
    }
    use crate::testing::{call, fresh};

    /// A healthy project: part `p` with features `a` and `b`.
    pub(crate) fn healthy() -> tempfile::TempDir {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        for id in ["a", "b"] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "p", "type": "sphere", "id": id, "params": {"radius": 1}}),
            )
            .unwrap();
        }
        dir
    }

    fn codes(root: &Path) -> Vec<(&'static str, Vec<String>)> {
        diagnose(root)
            .into_iter()
            .map(|i| (i.code, i.files))
            .collect()
    }

    fn w(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    #[test]
    fn a_healthy_project_has_no_issues() {
        let dir = healthy();
        assert_eq!(codes(dir.path()), []);
        assert_eq!(report(dir.path()).unwrap()["healthy"], true);
    }

    /// ryucad 28.B's Task 25: a cosmetic thread at its format is clean,
    /// and one past the newest is `format_too_new`. ryucad has no
    /// `format_too_low`: a file stamped below what it holds still reads
    /// and the writer restamps it.
    #[test]
    fn a_cosmetic_thread_at_its_format_is_clean() {
        let dir = healthy();
        let r = dir.path();
        let b = "parts/p/features/b.json";
        let face = |k: u8| json!({"feature": "a", "name": format!("{k:032x}")});
        let thread = |format: u64| {
            canonical::to_string(&json!({"format": format, "kind": "ryucad.feature",
                "type": "cosmetic_thread", "faces": [face(1)],
                "thread": {"standard": "iso_metric", "size": "M10", "class": "6g"}}))
        };
        w(r, b, &thread(crate::doc::thread::FORMAT));
        assert_eq!(codes(r), []);
        w(r, b, &thread(crate::doc::thread::FORMAT - 1));
        assert_eq!(codes(r), []);
        w(r, b, &thread(crate::doc::files::FEATURE_FORMAT + 1));
        assert_eq!(codes(r), [("format_too_new", vec![b.to_owned()])]);
    }

    #[test]
    fn parameters_are_checked_and_read() {
        let dir = healthy();
        let r = dir.path();
        let params = "parts/p/parameters.json";
        let a = "parts/p/features/a.json";
        let sphere = fs::read_to_string(r.join(a)).unwrap();
        let reads = sphere
            .replace("\"1 mm\"", "\"r * 2\"")
            .replace("\"format\": 1", "\"format\": 2");
        w(r, a, &reads);
        // Unknown until the parameter exists.
        assert_eq!(codes(r), [("invalid_document", vec![a.to_owned()])]);
        let good = canonical::to_string(&json!({"format": 1, "kind": "ryucad.parameters",
                                                "parameters": {"r": "1 mm"}}));
        w(r, params, &good);
        assert_eq!(codes(r), []);
        w(r, params, &good.replace('\n', "\r\n"));
        assert_eq!(codes(r), [("non_canonical", vec![params.to_owned()])]);
        // A broken parameters file is reported once, not for each reader.
        w(r, params, "{");
        assert_eq!(codes(r), [("invalid_json", vec![params.to_owned()])]);
        w(r, params, &good.replace("\"r\"", "\"R\""));
        assert_eq!(codes(r), [("invalid_document", vec![params.to_owned()])]);
        w(r, "parts/p/parameters (1).json", &good);
        assert!(codes(r).contains(&(
            "sync_conflict_copy",
            vec!["parts/p/parameters (1).json".to_owned(), params.to_owned()]
        )));
    }

    #[test]
    fn imported_files_are_checked_against_their_readers() {
        let dir = healthy();
        let r = dir.path();
        let bytes = crate::import::tests::occt("box_ap214.stp");
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let i = "parts/p/features/i.json";
        let feature = |h: &str| {
            canonical::to_string(
                &json!({"body": 0, "file": {"blake3": h, "path": "imports/box.step"},
                                         "format": 5, "kind": "ryucad.feature", "type": "import"}),
            )
        };
        w(r, i, &feature(&hash));
        w(
            r,
            "parts/p/part.json",
            &canonical::to_string(&json!({"features": ["a", "b", "i"], "format": 1,
                                          "kind": "ryucad.part"})),
        );
        let path = "imports/box.step".to_owned();
        assert_eq!(
            codes(r),
            [("import_file_missing", vec![i.to_owned(), path.clone()])]
        );
        assert!(offered(r).is_empty());
        fs::create_dir_all(r.join("imports")).unwrap();
        fs::write(r.join(&path), &bytes).unwrap();
        assert_eq!(codes(r), []);
        // Replaced by hand.
        fs::write(r.join(&path), b"ISO-10303-21;").unwrap();
        assert_eq!(
            codes(r),
            [("import_file_changed", vec![i.to_owned(), path.clone()])]
        );
        fs::write(r.join(&path), &bytes).unwrap();
        // A file nothing reads, and names that aren't imports'.
        fs::write(r.join("imports/old.step"), b"x").unwrap();
        fs::write(r.join("imports/Notes.txt"), b"x").unwrap();
        assert_eq!(
            codes(r),
            [
                ("unknown_file", vec!["imports/Notes.txt".to_owned()]),
                ("import_unused", vec!["imports/old.step".to_owned()]),
            ]
        );
        let repairs = offered(r);
        let delete = repairs
            .keys()
            .find(|k| k.starts_with("import_unused:delete:"))
            .unwrap()
            .clone();
        fix(r, &[&repairs[&delete]], Params::default());
        assert!(!r.join("imports/old.step").exists());
        fs::remove_file(r.join("imports/Notes.txt")).unwrap();
        assert_eq!(codes(r), []);
    }

    #[test]
    fn font_files_are_checked_against_their_texts() {
        let dir = healthy();
        let r = dir.path();
        let bytes = ryu_draw::font::outline::Bundled::InterRegular.bytes();
        let hash = blake3::hash(bytes).to_hex().to_string();
        let t = "parts/p/features/t.json";
        let sketch = |h: &str| {
            canonical::to_string(&json!({
                "format": crate::doc::sketch::TEXT_FORMAT, "kind": "ryucad.feature",
                "type": "sketch", "plane": "xy", "constraints": {},
                "entities": {
                    "p1": {"type": "point", "m": [0, 0]},
                    "t1": {"type": "text", "text": "A", "height": "3 mm", "at": "p1",
                           "font": {"file": "fonts/inter.ttf", "blake3": h}},
                    "t2": {"type": "text", "text": "B", "height": "3 mm", "at": "p1",
                           "font": {"file": "fonts/inter.ttf", "blake3": h}}}}))
        };
        w(r, t, &sketch(&hash));
        w(
            r,
            "parts/p/part.json",
            &canonical::to_string(&json!({"features": ["a", "b", "t"], "format": 1,
                                          "kind": "ryucad.part"})),
        );
        let fonts = |r: &std::path::Path| -> Vec<(&'static str, Vec<String>)> {
            codes(r)
                .into_iter()
                .filter(|(c, _)| c.starts_with("font_"))
                .collect()
        };
        let path = "fonts/inter.ttf".to_owned();
        assert_eq!(
            fonts(r),
            [("font_file_missing", vec![t.to_owned(), path.clone()])]
        );
        fs::create_dir_all(r.join("fonts")).unwrap();
        fs::write(r.join(&path), bytes).unwrap();
        assert_eq!(fonts(r), []);
        // Replaced by another face: both texts re-recorded in one change.
        let other = ryu_draw::font::outline::Bundled::InterSemiBold.bytes();
        fs::write(r.join(&path), other).unwrap();
        assert_eq!(
            fonts(r),
            [("font_file_changed", vec![t.to_owned(), path.clone()])]
        );
        let repairs = offered(r);
        let rehash = repairs
            .keys()
            .find(|k| k.starts_with("font_file_changed:rehash:"))
            .unwrap()
            .clone();
        fix(r, &[&repairs[&rehash]], Params::default());
        let now = blake3::hash(other).to_hex().to_string();
        assert_eq!(fs::read_to_string(r.join(t)).unwrap(), sketch(&now));
        assert_eq!(fonts(r), []);
        // A file no text reads, and a name that isn't a font's.
        fs::write(r.join("fonts/old.otf"), b"x").unwrap();
        fs::write(r.join("fonts/Notes.txt"), b"x").unwrap();
        let c = codes(r);
        assert!(
            c.contains(&("font_unused", vec!["fonts/old.otf".to_owned()])),
            "{c:?}"
        );
        assert!(
            c.contains(&("unknown_file", vec!["fonts/Notes.txt".to_owned()])),
            "{c:?}"
        );
        fs::remove_file(r.join("fonts/old.otf")).unwrap();
        fs::remove_file(r.join("fonts/Notes.txt")).unwrap();
        // In a repository that hasn't added it, the file a text reads is
        // untracked; added, it isn't.
        let git = |args: &[&str]| {
            let out = ryupdm::git_env::isolated()
                .args(args)
                .current_dir(r)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        assert_eq!(fonts(r), [("font_untracked", vec![path.clone()])]);
        git(&["add", "fonts/inter.ttf"]);
        assert_eq!(fonts(r), []);
    }

    /// #1972's review: a text's font path that isn't a project font's
    /// (absolute, through `..`, a device) is never read, hashed, nor
    /// re-recorded by a repair; and a project font that is a link to a
    /// device is no file, there or in the project's load.
    #[test]
    fn font_paths_outside_the_project_are_never_read() {
        let dir = healthy();
        let r = dir.path();
        let outside = tempfile::tempdir().unwrap();
        let theirs = outside.path().join("secret.ttf");
        fs::write(&theirs, b"not yours").unwrap();
        let zero = "0".repeat(64);
        let t = "parts/p/features/t.json";
        w(
            r,
            "parts/p/part.json",
            &canonical::to_string(&json!({"features": ["a", "b", "t"], "format": 1,
                                          "kind": "ryucad.part"})),
        );
        let up = format!(
            "fonts/{}/secret.ttf",
            std::iter::repeat_n("..", r.components().count() + 1)
                .collect::<Vec<_>>()
                .join("/")
        );
        for path in [
            theirs.to_str().unwrap().to_owned(),
            "/dev/zero".to_owned(),
            "../secret.ttf".to_owned(),
            up,
            // Windows' separator and drives: outside the project there.
            r"fonts/..\..\..\secret.ttf".to_owned(),
            "fonts/C:secret.ttf".to_owned(),
        ] {
            let sketch = canonical::to_string(&json!({
                "format": crate::doc::sketch::TEXT_FORMAT, "kind": "ryucad.feature",
                "type": "sketch", "plane": "xy", "constraints": {},
                "entities": {
                    "p1": {"type": "point", "m": [0, 0]},
                    "t1": {"type": "text", "text": "A", "height": "3 mm", "at": "p1",
                           "font": {"file": path, "blake3": zero}}}}));
            w(r, t, &sketch);
            let issues = diagnose(r);
            assert!(
                issues
                    .iter()
                    .all(|i| !i.code.starts_with("font_file") && !i.files.contains(&path)),
                "{path}: {:?}",
                issues
                    .iter()
                    .map(|i| (i.code, &i.files))
                    .collect::<Vec<_>>()
            );
            let repairs = offered(r);
            assert!(
                repairs.keys().all(|k| !k.starts_with("font_file")),
                "{path}: {repairs:?}"
            );
            assert_eq!(fs::read_to_string(r.join(t)).unwrap(), sketch, "{path}");
        }
        // A project font that links to a device is missing, not read.
        #[cfg(unix)]
        {
            let path = "fonts/zero.ttf".to_owned();
            fs::create_dir_all(r.join("fonts")).unwrap();
            std::os::unix::fs::symlink("/dev/zero", r.join(&path)).unwrap();
            w(
                r,
                t,
                &canonical::to_string(&json!({
                    "format": crate::doc::sketch::TEXT_FORMAT, "kind": "ryucad.feature",
                    "type": "sketch", "plane": "xy", "constraints": {},
                    "entities": {
                        "p1": {"type": "point", "m": [0, 0]},
                        "t1": {"type": "text", "text": "A", "height": "3 mm", "at": "p1",
                               "font": {"file": path, "blake3": zero}}}})),
            );
            let c = codes(r);
            assert!(
                c.contains(&("font_file_missing", vec![t.to_owned(), path.clone()])),
                "{c:?}"
            );
            assert!(
                !c.iter().any(|(code, _)| *code == "font_file_changed"),
                "{c:?}"
            );
        }
    }

    #[test]
    fn a_stale_sketch_is_solved_and_written() {
        let dir = healthy();
        let r = dir.path();
        let params = "parts/p/parameters.json";
        let s = "parts/p/features/s.json";
        let width = |w: &str| {
            canonical::to_string(&json!({"format": 1, "kind": "ryucad.parameters",
                                         "parameters": {"width": w}}))
        };
        w(r, params, &width("20 mm"));
        w(
            r,
            s,
            &canonical::to_string(&crate::doc::fixtures::rectangle()),
        );
        w(
            r,
            "parts/p/part.json",
            &canonical::to_string(&json!({"features": ["a", "b", "s"], "format": 1,
                                          "kind": "ryucad.part"})),
        );
        assert_eq!(codes(r), []);
        // Edited behind ryucad's back: reported, never written.
        w(r, params, &width("15 mm"));
        assert_eq!(
            codes(r),
            [("sketch_stale", vec![s.to_owned(), params.to_owned()])]
        );
        let before = fs::read_to_string(r.join(s)).unwrap();
        let repairs = offered(r);
        assert_eq!(fs::read_to_string(r.join(s)).unwrap(), before);
        assert_eq!(repairs.keys().collect::<Vec<_>>(), ["sketch_stale:solve:s"]);
        fix(r, &[&repairs["sketch_stale:solve:s"]], Params::default());
        assert_eq!(codes(r), []);
        // A sketch that can't be solved isn't stale, it's failing: rebuild says so.
        w(r, params, &width("50 mm"));
        assert_eq!(codes(r), []);
    }

    #[test]
    fn a_stale_projection_is_solved_in_its_part() {
        use crate::testing::{call, fresh};
        let (dir, mut s) = fresh();
        let r = dir.path();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b", "params": {"x": 20, "y": 10, "z": 5}}),
        )
        .unwrap();
        let body = call(&mut s, "inspect", json!({"part": "p", "feature": "b"})).unwrap()["bodies"]
            [0]
        .clone();
        let corner = crate::sketch::tests::vertex_at(&body, [0.02, 0.01, 0.005]);
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s"}),
        )
        .unwrap();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": [
                {"op": "add", "type": "point", "projected": format!("p/b/{corner}")}
            ]}),
        )
        .unwrap();
        assert_eq!(codes(r), []);
        // The box widens behind ryucad's back.
        let b = "parts/p/features/b.json";
        let text = fs::read_to_string(r.join(b))
            .unwrap()
            .replace("20 mm", "30 mm");
        w(r, b, &text);
        let sk = "parts/p/features/s.json";
        assert_eq!(
            codes(r),
            [("sketch_stale", vec![sk.to_owned(), b.to_owned()])]
        );
        let repairs = offered(r);
        fix(r, &[&repairs["sketch_stale:solve:s"]], Params::default());
        assert_eq!(codes(r), []);
        let v: Value = serde_json::from_str(&fs::read_to_string(r.join(sk)).unwrap()).unwrap();
        assert_eq!(v["entities"]["p1"]["m"], json!([0.03, 0.01]));
    }

    #[test]
    fn every_kind_of_damage_is_named() {
        let dir = healthy();
        let r = dir.path();
        let f = |n: &str| format!("parts/p/features/{n}.json");
        let index = "parts/p/part.json".to_owned();
        let sphere = fs::read_to_string(r.join(f("a"))).unwrap();
        // An orphan, a listed feature gone, a sync copy, a bad name, an
        // unknown file, a non-canonical file, invalid JSON, conflict
        // markers, an invalid document, a newer format, a merge's
        // conflict record.
        w(r, &f("c"), &sphere);
        fs::remove_file(r.join(f("b"))).unwrap();
        w(r, "parts/p/features/a (1).json", &sphere);
        w(r, "parts/p/features/Hole.json", &sphere);
        w(r, "parts/p/features/notes.txt", "hi");
        // ryupdm's properties belong in a part; a sync copy of them doesn't.
        let props = canonical::to_string(&json!({"format": 1, "kind": "ryupdm.properties"}));
        w(r, "parts/p/properties.json", &props);
        w(r, "parts/p/properties (1).json", &props);
        w(r, &f("d"), &sphere.replace('\n', "\r\n"));
        w(r, &f("e"), "{");
        w(r, &f("g"), "<<<<<<< HEAD\n{}\n=======\n{}\n>>>>>>> other\n");
        w(r, &f("h"), "{}");
        w(
            r,
            &f("i"),
            &sphere.replace(
                "\"format\": 1",
                &format!("\"format\": {}", crate::doc::files::FEATURE_FORMAT + 1),
            ),
        );
        w(
            r,
            &f("j"),
            &sphere.replace(
                "{\n",
                "{\n  \"conflicts\": {\n    \"/params/radius\": {\n      \"kind\": \"value\"\n    }\n  },\n",
            ),
        );
        let got = codes(r);
        let want: Vec<(&str, Vec<String>)> = vec![
            (
                "sync_conflict_copy",
                vec![
                    "parts/p/properties (1).json".into(),
                    "parts/p/properties.json".into(),
                ],
            ),
            (
                "invalid_file_name",
                vec!["parts/p/features/Hole.json".into()],
            ),
            (
                "sync_conflict_copy",
                vec!["parts/p/features/a (1).json".into(), f("a")],
            ),
            ("unknown_file", vec!["parts/p/features/notes.txt".into()]),
            ("non_canonical", vec![f("d")]),
            ("invalid_json", vec![f("e")]),
            ("conflict_markers", vec![f("g")]),
            ("invalid_document", vec![f("h")]),
            ("format_too_new", vec![f("i")]),
            ("merge_conflict", vec![f("j")]),
            ("listed_feature_missing", vec![f("b"), index.clone()]),
            ("orphan_feature", vec![f("c"), index.clone()]),
            ("orphan_feature", vec![f("d"), index.clone()]),
            ("orphan_feature", vec![f("e"), index.clone()]),
            ("orphan_feature", vec![f("g"), index.clone()]),
            ("orphan_feature", vec![f("h"), index.clone()]),
            ("orphan_feature", vec![f("i"), index.clone()]),
            ("orphan_feature", vec![f("j"), index.clone()]),
        ];
        assert_eq!(got, want);
        let rep = report(r).unwrap();
        assert_eq!(rep["healthy"], false);
        assert!(rep["errors"].as_u64().unwrap() > 0);
    }

    #[test]
    fn names_that_differ_only_in_case_collide() {
        let dir = healthy();
        let r = dir.path();
        w(r, "parts/Q/part.json", "{}");
        if r.join("parts/q").exists() {
            // A case-insensitive file system (macOS and Windows by
            // default) can't hold both names, which is the point.
            return;
        }
        w(
            r,
            "parts/q/part.json",
            r#"{"features":[],"format":1,"kind":"ryucad.part"}"#,
        );
        let want: Vec<(&str, Vec<String>)> = vec![
            // Byte order: upper case first.
            ("case_collision", vec!["parts/Q".into(), "parts/q".into()]),
            // Written by hand above, so not canonical.
            ("non_canonical", vec!["parts/q/part.json".into()]),
        ];
        assert_eq!(codes(r), want);
    }

    #[test]
    fn a_lost_manifest_and_index() {
        let dir = healthy();
        let r = dir.path();
        fs::remove_file(r.join(MANIFEST)).unwrap();
        fs::remove_file(r.join("parts/p/part.json")).unwrap();
        w(r, "ryucad (conflicted copy).json", "{}");
        assert_eq!(
            codes(r),
            [
                ("missing_manifest", vec![MANIFEST.to_owned()]),
                (
                    "sync_conflict_copy",
                    vec![
                        "ryucad (conflicted copy).json".to_owned(),
                        MANIFEST.to_owned()
                    ]
                ),
                ("missing_part_index", vec!["parts/p/part.json".to_owned()]),
            ]
        );
    }

    #[test]
    fn sync_copies_by_tool() {
        let o = ["boss", "boss-plate"];
        for (stem, want) in [
            ("boss (1)", Some("boss")),
            ("boss (Dana's conflicted copy 2026-10-16)", Some("boss")),
            ("boss - Copy", Some("boss")),
            ("boss - Copy (2)", Some("boss")),
            ("boss copy", Some("boss")),
            ("boss copy 3", Some("boss")),
            ("boss-DESKTOP-1A2B", Some("boss")),
            ("boss-plate (1)", Some("boss-plate")),
            ("boss-plate", None),
            ("boss-lower", None),
            ("bossy (1)", None),
        ] {
            assert_eq!(copy_of(stem, &o), want, "{stem}");
        }
    }

    #[test]
    fn a_project_in_a_synced_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("OneDrive - Seiraiyu").join("cad");
        fs::create_dir_all(&root).unwrap();
        crate::server::init(&root, None).unwrap();
        let got = codes(&root);
        assert_eq!(got, [("cloud_sync_folder", vec![])]);
        assert_eq!(diagnose(&root)[0].severity, "warning");
    }

    /// The IDs of the repairs offered now, by issue code and action.
    fn offered(root: &Path) -> BTreeMap<String, String> {
        let v = report(root).unwrap();
        let mut out = BTreeMap::new();
        for i in v["issues"].as_array().unwrap() {
            for r in i["repairs"].as_array().unwrap() {
                let id = r["id"].as_str().unwrap().to_owned();
                let mut parts = id.splitn(3, ':');
                let (code, action) = (parts.next().unwrap(), parts.next().unwrap());
                out.insert(
                    format!(
                        "{code}:{action}:{}",
                        stem_of(i["files"][0].as_str().unwrap())
                    ),
                    id,
                );
            }
        }
        out
    }

    fn fix(root: &Path, ids: &[&String], params: Params) -> Value {
        let ids: Vec<String> = ids.iter().map(|s| (*s).clone()).collect();
        repair(root, &ids, &params).unwrap()
    }

    #[test]
    fn a_bad_approval_rule_is_a_settings_error() {
        let dir = healthy();
        let r = dir.path();
        // The project has its ID, so only the settings are at fault.
        let mut s = crate::session::Session::open(r).unwrap();
        call(&mut s, "pdm.init", json!({})).unwrap();
        w(
            r,
            "ryupdm.json",
            &canonical::to_string(&json!({
                "approvals": {"rules": [{"count": 2, "from": ["alice"], "parts": ["*"]}]},
                "format": 2, "kind": "ryupdm.config"})),
        );
        assert_eq!(
            codes(r),
            [("invalid_document", vec!["ryupdm.json".to_owned()])]
        );
        let report = diagnose(r);
        let i = report
            .iter()
            .find(|i| i.code == "invalid_document")
            .unwrap();
        assert!(
            i.message
                .contains("count must be a whole number from 1 to 1"),
            "{}",
            i.message
        );
        assert_eq!(i.severity, "error");
    }

    #[test]
    fn pdm_files_are_read_and_judged() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        call(&mut s, "part.create", json!({"part": "q"})).unwrap();
        call(
            &mut s,
            "props.set",
            json!({"part": "p", "properties": {"number": "1"}}),
        )
        .unwrap();
        call(
            &mut s,
            "props.set",
            json!({"part": "q", "properties": {"number": "2"}}),
        )
        .unwrap();
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        // Two parts with one number, and a property nobody declared: by
        // hand, as a merge might leave them.
        w(
            r,
            "parts/q/properties.json",
            &canonical::to_string(
                &json!({"format": 1, "kind": "ryupdm.properties", "number": "1", "x": 1}),
            ),
        );
        let p = "parts/p/properties.json".to_owned();
        let q = "parts/q/properties.json".to_owned();
        assert_eq!(
            codes(r),
            [
                ("part_number_duplicate", vec![p.clone(), q.clone()]),
                ("property_unknown", vec![q.clone()]),
                ("part_number_duplicate", vec![q.clone(), p.clone()]),
            ]
        );
        w(r, &q, "{");
        w(
            r,
            "ryupdm.json",
            "{\"format\": 1, \"kind\": \"ryupdm.config\", \"revisions\": \"roman\"}",
        );
        assert_eq!(
            codes(r),
            [
                ("invalid_document", vec!["ryupdm.json".into()]),
                ("invalid_json", vec![q.clone()]),
            ]
        );
        assert_eq!(report(r).unwrap()["errors"], 2);
    }

    #[test]
    fn named_views_are_read() {
        let dir = healthy();
        let r = dir.path();
        let view = json!({"eye_m": [0.1, -0.1, 0.1], "format": 1, "fov_deg": 30,
                          "kind": "ryucad.view", "projection": "perspective",
                          "target_m": [0, 0, 0], "up": [0, 0, 1]});
        w(r, "parts/p/views/detail.json", &canonical::to_string(&view));
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        w(r, "parts/p/views/detail.json", &view.to_string());
        assert_eq!(
            codes(r),
            [(
                "non_canonical",
                vec!["parts/p/views/detail.json".to_owned()]
            )]
        );
        w(r, "parts/p/views/detail.json", &canonical::to_string(&view));
        w(r, "parts/p/views/top.json", &canonical::to_string(&view));
        w(r, "parts/p/views/notes.txt", "");
        let mut bad = view.clone();
        bad["fov_deg"] = json!(0);
        w(r, "parts/p/views/wide.json", &canonical::to_string(&bad));
        assert_eq!(
            codes(r),
            [
                ("unknown_file", vec!["parts/p/views/notes.txt".to_owned()]),
                (
                    "invalid_document",
                    vec!["parts/p/views/top.json".to_owned()]
                ),
                (
                    "invalid_document",
                    vec!["parts/p/views/wide.json".to_owned()]
                ),
            ]
        );
    }

    #[test]
    fn explodes_are_read_and_their_steps_judged() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "asm", "kind": "assembly"}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "asm", "type": "instance", "id": "one", "of": "p"}),
        )
        .unwrap();
        drop(s);
        let file = |instance: &str| {
            json!({"format": 1, "kind": "ryucad.explode",
                   "steps": [{"instances": [instance], "translate": ["0 mm", "0 mm", "5 mm"]}]})
        };
        let at = "parts/asm/explodes/apart.json";
        w(r, at, &canonical::to_string(&file("one")));
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        w(r, at, &file("one").to_string());
        assert_eq!(codes(r), [("non_canonical", vec![at.to_owned()])]);
        w(r, at, &canonical::to_string(&file("gone")));
        let found = diagnose(r);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            (found[0].code, found[0].severity),
            ("explode_unresolved", "warning")
        );
        assert!(found[0].message.contains("gone"), "{}", found[0].message);
        w(
            r,
            at,
            "{\"format\": 1, \"kind\": \"ryucad.explode\", \"steps\": []}",
        );
        w(r, "parts/asm/explodes/notes.txt", "");
        // In a part, an explode is the wrong kind of file.
        w(
            r,
            "parts/p/explodes/apart.json",
            &canonical::to_string(&file("one")),
        );
        assert_eq!(
            codes(r),
            [
                (
                    "unknown_file",
                    vec!["parts/asm/explodes/notes.txt".to_owned()]
                ),
                ("invalid_document", vec![at.to_owned()]),
                (
                    "invalid_document",
                    vec!["parts/p/explodes/apart.json".to_owned()]
                ),
            ]
        );
    }

    #[test]
    fn motions_are_read_and_their_drives_judged() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "asm", "kind": "assembly"}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "asm", "type": "instance", "id": "one", "of": "p"}),
        )
        .unwrap();
        drop(s);
        let file = |instance: &str| {
            json!({"format": 1, "kind": "ryucad.motion", "steps": 3,
                   "drives": [{"instances": [instance],
                               "translate": {"direction": "z", "from": "0 mm", "to": "5 mm"}}]})
        };
        let at = "parts/asm/motions/lift.json";
        w(r, at, &canonical::to_string(&file("one")));
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        w(r, at, &file("one").to_string());
        assert_eq!(codes(r), [("non_canonical", vec![at.to_owned()])]);
        w(r, at, &canonical::to_string(&file("gone")));
        let found = diagnose(r);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            (found[0].code, found[0].severity),
            ("motion_unresolved", "warning")
        );
        assert!(found[0].message.contains("gone"), "{}", found[0].message);
        w(
            r,
            at,
            "{\"format\": 1, \"kind\": \"ryucad.motion\", \"drives\": []}",
        );
        w(r, "parts/asm/motions/notes.txt", "");
        // In a part, a motion is the wrong kind of file.
        w(
            r,
            "parts/p/motions/lift.json",
            &canonical::to_string(&file("one")),
        );
        assert_eq!(
            codes(r),
            [
                (
                    "unknown_file",
                    vec!["parts/asm/motions/notes.txt".to_owned()]
                ),
                ("invalid_document", vec![at.to_owned()]),
                (
                    "invalid_document",
                    vec!["parts/p/motions/lift.json".to_owned()]
                ),
            ]
        );
    }

    #[test]
    fn appearance_is_read_and_its_entries_judged() {
        let dir = healthy();
        let r = dir.path();
        let file =
            |solids: Value| json!({"format": 1, "kind": "ryucad.appearance", "solids": solids});
        let at = "parts/p/appearance.json";
        w(
            r,
            at,
            &canonical::to_string(&file(json!({"a": {"opacity": 0.5}}))),
        );
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        w(r, at, &file(json!({"a": {"opacity": 0.5}})).to_string());
        assert_eq!(codes(r), [("non_canonical", vec![at.to_owned()])]);
        w(
            r,
            at,
            &canonical::to_string(&file(json!({"a": {"opacity": 2}}))),
        );
        assert_eq!(codes(r), [("invalid_document", vec![at.to_owned()])]);
        let occurrences = json!({"format": 1, "kind": "ryucad.appearance",
                                 "occurrences": {"i": {"opacity": 0.5}}});
        w(r, at, &canonical::to_string(&occurrences));
        assert_eq!(codes(r), [("invalid_document", vec![at.to_owned()])]);
        w(r, "parts/p/appearance (1).json", "{}");
        w(
            r,
            at,
            &canonical::to_string(&file(json!({"a": {"opacity": 0.5},
                                                     "gone": {"colour": "#000000"}}))),
        );
        let found = diagnose(r);
        assert_eq!(
            found
                .iter()
                .map(|i| (i.code, i.files.clone()))
                .collect::<Vec<_>>(),
            [
                (
                    "sync_conflict_copy",
                    vec!["parts/p/appearance (1).json".to_owned(), at.to_owned()]
                ),
                ("appearance_unresolved", vec![at.to_owned()]),
            ]
        );
        assert_eq!(found[1].severity, "warning");
        assert!(
            found[1].message.contains("ryucad colour p/gone --clear"),
            "{}",
            found[1].message
        );
    }

    #[test]
    fn project_parameters_are_read_and_shadows_reported() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        call(
            &mut s,
            "param.set",
            json!({"scope": "project", "parameters": {"wall": "1 mm"}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "a", "params": {"radius": "wall"}}),
        )
        .unwrap();
        // A feature reading a project parameter is sound.
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        // A part parameter of the same name (a merge, an edit by hand) is
        // reported once, naming both files, not again for what reads it.
        w(
            r,
            "parts/p/parameters.json",
            &canonical::to_string(&json!({"format": 1, "kind": "ryucad.parameters",
                                          "parameters": {"wall": "2 mm"}})),
        );
        assert_eq!(
            codes(r),
            [(
                "parameter_shadows",
                vec![
                    "parts/p/parameters.json".to_owned(),
                    "parameters.json".to_owned()
                ]
            )]
        );
        fs::remove_file(r.join("parts/p/parameters.json")).unwrap();
        // The root file is read as a part's is.
        w(
            r,
            "parameters.json",
            "{\"format\": 1, \"kind\": \"ryucad.parameters\"}",
        );
        assert_eq!(
            codes(r),
            [("invalid_document", vec!["parameters.json".to_owned()])]
        );
        w(
            r,
            "parameters.json",
            &serde_json::to_string(&json!({"format": 1, "kind": "ryucad.parameters",
                                           "parameters": {"wall": "1 mm"}}))
            .unwrap(),
        );
        assert_eq!(
            codes(r),
            [("non_canonical", vec!["parameters.json".to_owned()])]
        );
    }

    #[test]
    fn materials_are_read_and_parts_judged() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        let material = |s: &mut crate::session::Session, m: &str| {
            call(
                s,
                "props.set",
                json!({"part": "p", "properties": {"material": m}}),
            )
            .unwrap();
        };
        // No library: nothing to judge a material by.
        material(&mut s, "brass");
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        let library = json!({"format": 1, "kind": "ryucad.materials",
                             "materials": {"steel": {"density": "7850 kg/m^3"}}});
        w(r, "materials.json", &canonical::to_string(&library));
        let both = vec![
            "parts/p/properties.json".to_owned(),
            "materials.json".to_owned(),
        ];
        assert_eq!(codes(r), [("material_unknown", both)]);
        material(&mut s, "steel");
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        w(
            r,
            "materials.json",
            "{\"format\": 1, \"kind\": \"ryucad.materials\"}",
        );
        assert_eq!(
            codes(r),
            [("invalid_document", vec!["materials.json".to_owned()])]
        );
        w(
            r,
            "materials.json",
            &serde_json::to_string(&library).unwrap(),
        );
        assert_eq!(
            codes(r),
            [("non_canonical", vec!["materials.json".to_owned()])]
        );
    }

    /// A release record of `part`'s `label`, as ryupdm writes one.
    fn record(part: &str, label: &str) -> Value {
        json!({"built_with": {"commit": "c", "ryucad": "0", "ryukei": "0"},
               "content": "c".repeat(64), "format": 1, "kind": "ryupdm.release",
               "label": label, "part": part, "project": "0123456789abcdef0123456789abcdef",
               "properties": {}, "released_by": {"participant": "agent"}, "results": {},
               "supersedes": null})
    }

    #[test]
    fn release_records_are_read_where_they_lie() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        call(&mut s, "pdm.init", json!({})).unwrap();
        fs::create_dir_all(r.join("releases/p")).unwrap();
        let a = canonical::to_string(&record("p", "A"));
        w(r, "releases/p/A.json", &a);
        assert!(codes(r).is_empty(), "{:?}", codes(r));
        fs::create_dir_all(r.join("releases/Bad Name")).unwrap();
        let mut newer = record("p", "C");
        newer["format"] = json!(2);
        w(r, "releases/p/A (1).json", &a);
        w(
            r,
            "releases/p/B.json",
            &a.replace('\n', "\r\n").replace("\"A\"", "\"B\""),
        );
        w(r, "releases/p/C.json", &canonical::to_string(&newer));
        w(
            r,
            "releases/p/D.json",
            &canonical::to_string(&record("q", "D")),
        );
        w(r, "releases/p/E.obsolete.json", "{");
        w(r, "releases/p/notes.txt", "hi");
        w(r, "releases/stray.json", "{}");
        let p = |n: &str| format!("releases/p/{n}");
        assert_eq!(
            codes(r),
            [
                ("unknown_file", vec!["releases/Bad Name".into()]),
                ("unknown_file", vec!["releases/stray.json".into()]),
                ("sync_conflict_copy", vec![p("A (1).json"), p("A.json")]),
                ("unknown_file", vec![p("notes.txt")]),
                ("non_canonical", vec![p("B.json")]),
                ("format_too_new", vec![p("C.json")]),
                ("invalid_document", vec![p("D.json")]),
                ("invalid_json", vec![p("E.obsolete.json")]),
            ]
        );
    }

    #[test]
    fn a_project_that_lost_its_id_gets_it_back() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        let id = call(&mut s, "pdm.init", json!({})).unwrap()["project"].clone();
        let with_id = fs::read_to_string(r.join(MANIFEST)).unwrap();
        let without = canonical::to_string(&Manifest::new(Unit::Mm).to_json());
        w(r, MANIFEST, &without);
        let files = vec![MANIFEST.to_owned(), PDM_CONFIG.to_owned()];
        assert_eq!(codes(r), [("project_id_missing", files.clone())]);
        // With no record naming one, a new ID: the same in the report and
        // the repair.
        let rep = report(r).unwrap();
        let shown = rep["issues"][0]["repairs"][0]["changes"][0]["content"].clone();
        let new = offered(r);
        fix(
            r,
            &[&new["project_id_missing:write:ryucad"]],
            Params::default(),
        );
        assert_eq!(
            fs::read_to_string(r.join(MANIFEST)).unwrap(),
            shown.as_str().unwrap()
        );
        assert!(codes(r).is_empty());
        // With a record, its ID.
        w(r, MANIFEST, &without);
        fs::create_dir_all(r.join("releases/p")).unwrap();
        w(r, "releases/p/A.json", &format!("{{\"project\": {id}}}"));
        let new = offered(r);
        fix(
            r,
            &[&new["project_id_missing:write:ryucad"]],
            Params::default(),
        );
        assert_eq!(fs::read_to_string(r.join(MANIFEST)).unwrap(), with_id);
    }

    #[test]
    fn orphans_are_adopted_or_deleted_and_copies_resolved() {
        let dir = healthy();
        let r = dir.path();
        let a = fs::read_to_string(r.join("parts/p/features/a.json")).unwrap();
        w(r, "parts/p/features/c.json", &a);
        w(r, "parts/p/features/d.json", &a);
        w(r, "parts/p/features/b (1).json", &a.replace("1 mm", "5 mm"));
        let ids = offered(r);
        // Planning writes nothing.
        assert_eq!(diagnose(r).len(), 3);
        // Two repairs on one part.json compose, and a copy is taken.
        let out = fix(
            r,
            &[
                &ids["orphan_feature:adopt:c"],
                &ids["orphan_feature:delete:d"],
                &ids["sync_conflict_copy:use-copy:b (1)"],
            ],
            Params::default(),
        );
        assert_eq!(out["skipped"], json!([]));
        assert_eq!(out["report"]["healthy"], true, "{out}");
        let list = listed(r, "p").unwrap().features;
        assert_eq!(
            list.iter().map(Id::as_str).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert!(!r.join("parts/p/features/d.json").exists());
        let b = fs::read_to_string(r.join("parts/p/features/b.json")).unwrap();
        assert!(b.contains("5 mm"));
    }

    #[test]
    fn a_repair_planned_on_old_files_is_refused() {
        let dir = healthy();
        let r = dir.path();
        let a = fs::read_to_string(r.join("parts/p/features/a.json")).unwrap();
        w(r, "parts/p/features/c.json", &a);
        let ids = offered(r);
        w(r, "parts/p/features/c.json", &a.replace("1 mm", "2 mm"));
        let e = repair(
            r,
            &[ids["orphan_feature:adopt:c"].clone()],
            &Params::default(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::RepairConflict);
        // Nothing was done.
        assert_eq!(listed(r, "p").unwrap().features.len(), 2);
    }

    #[test]
    fn a_lost_assembly_list_comes_back_as_an_assembly() {
        let dir = healthy();
        let r = dir.path();
        w(
            r,
            "parts/frame/features/i1.json",
            &canonical::to_string(&json!({
                "format": 4, "kind": "ryucad.feature", "type": "instance", "part": "p",
                "rev": "working",
                "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]},
            })),
        );
        let ids = offered(r);
        let out = fix(
            r,
            &[&ids["missing_part_index:recreate:part"]],
            Params::default(),
        );
        assert_eq!(out["skipped"], json!([]), "{out}");
        let list = listed(r, "frame").unwrap();
        assert_eq!(list.kind, PartKind::Assembly);
        assert_eq!(list.features.len(), 1);
    }

    #[test]
    fn item_numbers_missing_shared_or_unused_are_repaired() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        call(&mut s, "part.create", json!({"part": "q"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "q", "type": "sphere", "id": "a", "params": {"radius": 1}}),
        )
        .unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        )
        .unwrap();
        for (inst, of) in [("i1", "p"), ("i2", "q")] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": inst, "of": of}),
            )
            .unwrap();
        }
        assert_eq!(codes(r), []);
        let numbered = |items: Value| {
            let mut v: Value =
                serde_json::from_str(&fs::read_to_string(r.join("parts/frame/part.json")).unwrap())
                    .unwrap();
            v["items"] = items;
            w(r, "parts/frame/part.json", &canonical::to_string(&v));
        };
        let items = || listed(r, "frame").unwrap().items;
        let file = || vec!["parts/frame/part.json".to_owned()];
        // A hand edit drops q's number and numbers a part nothing places.
        numbered(json!({"p": 1, "gone": 2}));
        assert_eq!(
            codes(r),
            [("bom_item_missing", file()), ("bom_item_unused", file())]
        );
        let ids = offered(r);
        fix(
            r,
            &[
                &ids["bom_item_missing:assign_items:part"],
                &ids["bom_item_unused:remove:part"],
            ],
            Params::default(),
        );
        let id = |p: &str| Id::parse(p, "part").unwrap();
        assert_eq!(items(), [(id("p"), 1), (id("q"), 3)].into_iter().collect());
        // A merge leaves both parts at 1: the later one in the list moves.
        numbered(json!({"p": 1, "q": 1}));
        assert_eq!(codes(r), [("bom_item_duplicate", file())]);
        let ids = offered(r);
        let out = fix(
            r,
            &[&ids["bom_item_duplicate:renumber_items:part"]],
            Params::default(),
        );
        assert_eq!(out["report"]["healthy"], true, "{out}");
        assert_eq!(items(), [(id("p"), 1), (id("q"), 2)].into_iter().collect());
    }

    #[test]
    fn list_repairs_keep_an_assemblys_item_numbers() {
        let dir = healthy();
        let r = dir.path();
        let instance = canonical::to_string(&json!({
            "format": 4, "kind": "ryucad.feature", "type": "instance", "part": "p",
            "rev": "working",
            "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]},
        }));
        w(r, "parts/frame/features/i1.json", &instance);
        w(r, "parts/frame/features/i2.json", &instance);
        w(
            r,
            "parts/frame/part.json",
            &canonical::to_string(&json!({"features": ["i1"], "format": 3,
                "items": {"p": 4}, "kind": "ryucad.part", "part_kind": "assembly"})),
        );
        let ids = offered(r);
        fix(r, &[&ids["orphan_feature:adopt:i2"]], Params::default());
        let list = listed(r, "frame").unwrap();
        assert_eq!(list.features.len(), 2);
        assert_eq!(list.items[&Id::parse("p", "part").unwrap()], 4);
    }

    #[test]
    fn a_lost_manifest_and_index_come_back() {
        let dir = healthy();
        let r = dir.path();
        fs::remove_file(r.join(MANIFEST)).unwrap();
        fs::remove_file(r.join("parts/p/part.json")).unwrap();
        let ids = offered(r);
        // Two features and no history: the order must be given.
        let index = ids["missing_part_index:recreate:part"].clone();
        let e = repair(r, std::slice::from_ref(&index), &Params::default()).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        let bad = Params {
            order: Some(vec!["b".into()]),
            ..Params::default()
        };
        assert_eq!(
            repair(r, std::slice::from_ref(&index), &bad)
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
        let params = Params {
            unit: Some(Unit::In),
            order: Some(vec!["b".into(), "a".into()]),
        };
        let out = fix(
            r,
            &[&ids["missing_manifest:recreate:ryucad"], &index],
            params,
        );
        assert_eq!(out["report"]["healthy"], true, "{out}");
        let list = listed(r, "p").unwrap().features;
        assert_eq!(list.iter().map(Id::as_str).collect::<Vec<_>>(), ["b", "a"]);
        let m = fs::read_to_string(r.join(MANIFEST)).unwrap();
        assert!(m.contains("\"in\""));
        // The project opens again.
        crate::session::Session::open(r).unwrap();
    }

    /// Makes `r` a repository that registers ryucad with Git, whatever the
    /// user's own config says.
    /// Makes `r` a repository set up for ryucad, by hand: the test binary
    /// isn't ryucad, so `git install` would register the wrong program.
    pub(crate) fn in_repo(r: &Path) {
        use crate::drivers::{HOOKS, MERGE_DRIVER, RENAMES, TEXTCONV};
        let git = |args: &[&str]| crate::git::tests::git(r, args);
        git(&["init", "-q"]);
        git(&["config", RENAMES, "false"]);
        git(&["config", TEXTCONV, "ryucad git textconv"]);
        git(&[
            "config",
            MERGE_DRIVER,
            "ryucad git merge-driver %O %A %B %P",
        ]);
        let hooks = r.join(".git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        for h in HOOKS {
            // Someone's own hook that runs the check, harmless when Git
            // runs it (Git for Windows runs hooks that aren't executable).
            fs::write(hooks.join(h), "#!/bin/sh\n: ryucad merge status --hook\n").unwrap();
        }
        crate::drivers::write_attributes(r).unwrap();
    }

    #[test]
    fn a_repository_needs_the_attributes() {
        let dir = healthy();
        let r = dir.path();
        // Outside a repository, Git's files don't matter.
        assert_eq!(report(r).unwrap()["healthy"], true);
        in_repo(r);
        assert_eq!(report(r).unwrap()["healthy"], true);
        // An earlier ryucad's lines: the merge driver is missing.
        w(
            r,
            crate::drivers::ATTRIBUTES,
            "*.png binary\nryucad.json diff=ryucad\n",
        );
        let v = report(r).unwrap();
        assert_eq!(v["issues"][0]["code"], "gitattributes_missing");
        assert_eq!(v["issues"][0]["severity"], "warning");
        assert!(
            v["issues"][0]["message"]
                .as_str()
                .unwrap()
                .contains("parts/**/*.json merge=ryucad diff=ryucad text eol=lf")
        );
        let ids = offered(r);
        let out = fix(
            r,
            &[&ids["gitattributes_missing:write:"]],
            Params::default(),
        );
        assert_eq!(out["report"]["healthy"], true, "{out}");
        let text = fs::read_to_string(r.join(crate::drivers::ATTRIBUTES)).unwrap();
        assert!(text.starts_with("*.png binary\n# ryucad"), "{text}");
        assert!(!text.contains("\nryucad.json diff=ryucad\n"), "{text}");
    }

    /// Issue #163: the message names the lines missing, each whole and
    /// quoted, or says there is no file.
    #[test]
    fn the_attributes_message_names_what_is_missing() {
        let dir = healthy();
        let r = dir.path();
        in_repo(r);
        let message = |r: &Path| {
            let v = report(r).unwrap();
            assert_eq!(v["issues"][0]["code"], "gitattributes_missing", "{v}");
            v["issues"][0]["message"].as_str().unwrap().to_owned()
        };
        let why = ": Git won't read or merge the project's files through ryucad";
        fs::remove_file(r.join(crate::drivers::ATTRIBUTES)).unwrap();
        assert_eq!(message(r), format!("there is no .gitattributes{why}"));
        // Every line but one.
        let all = crate::drivers::with_lines("");
        w(
            r,
            crate::drivers::ATTRIBUTES,
            &all.replace(".gitattributes text eol=lf\n", ""),
        );
        assert_eq!(
            message(r),
            format!(".gitattributes lacks the line \".gitattributes text eol=lf\"{why}")
        );
        // An earlier ryucad's lines: every line is missing.
        w(
            r,
            crate::drivers::ATTRIBUTES,
            "ryucad.json diff=ryucad\nparts/**/*.json diff=ryucad\n",
        );
        let quoted: Vec<String> = crate::drivers::LINES
            .iter()
            .map(|l| format!("\"{l}\""))
            .collect();
        let (last, rest) = quoted.split_last().unwrap();
        assert_eq!(
            message(r),
            format!(
                ".gitattributes lacks the lines {} and {last}{why}",
                rest.join(", ")
            )
        );
    }

    #[test]
    fn a_clone_needs_the_drivers_and_the_hook() {
        let dir = healthy();
        let r = dir.path();
        in_repo(r);
        let git = |args: &[&str]| crate::git::tests::git(r, args);
        git(&["config", "--unset", crate::drivers::MERGE_DRIVER]);
        let hook = r.join(".git/hooks").join(crate::drivers::HOOKS[0]);
        fs::write(&hook, "#!/bin/sh\necho someone else's\n").unwrap();
        let v = report(r).unwrap();
        let codes: Vec<&str> = v["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["code"].as_str().unwrap())
            .collect();
        assert_eq!(codes, ["git_drivers_missing", "git_hook_foreign"]);
        assert!(
            v["issues"][0]["message"]
                .as_str()
                .unwrap()
                .contains("merge.ryucad.driver")
        );
        assert!(
            v["issues"][1]["message"]
                .as_str()
                .unwrap()
                .ends_with("' merge status --hook || exit 1")
        );
        fs::remove_file(&hook).unwrap();
        let v = report(r).unwrap();
        assert_eq!(v["issues"][1]["code"], "git_hook_missing");
        assert_eq!(v["warnings"], 2);
        // Renames left on are the drivers' issue too.
        git(&["config", crate::drivers::RENAMES, "true"]);
        let v = report(r).unwrap();
        let message = v["issues"][0]["message"].as_str().unwrap();
        assert!(message.contains("merge.renames"), "{message}");
        // A fresh clone's repair sets it all up, as `git install` there.
        let hook_fix = &v["issues"][1]["repairs"][0];
        assert_eq!(hook_fix["id"], "git_hook_missing:install:pre-merge-commit");
        assert_eq!(hook_fix["changes"], json!([{"action": "git_install"}]));
        let ids = [
            v["issues"][0]["repairs"][0]["id"]
                .as_str()
                .unwrap()
                .to_owned(),
            hook_fix["id"].as_str().unwrap().to_owned(),
        ];
        let out = repair(r, &ids, &Params::default()).unwrap();
        // The first did both; the second had nothing left to do.
        assert_eq!(out["applied"], json!([ids[0]]));
        assert_eq!(out["skipped"], json!([ids[1]]));
        assert_eq!(out["report"]["healthy"], true, "{out}");
        assert!(crate::drivers::setup(r).unwrap().missing.is_empty());
    }

    #[test]
    fn the_last_commit_restores_what_was_lost() {
        let dir = healthy();
        let r = dir.path();
        in_repo(r);
        crate::git::tests::git(r, &["add", "."]);
        crate::git::tests::git(r, &["commit", "-q", "-m", "start"]);
        // A deleted file, a broken one, and a lost index with history.
        fs::remove_file(r.join("parts/p/features/a.json")).unwrap();
        w(r, "parts/p/features/b.json", "{");
        let ids = offered(r);
        let out = fix(
            r,
            &[
                &ids["listed_feature_missing:restore:a"],
                &ids["invalid_json:restore:b"],
            ],
            Params::default(),
        );
        assert_eq!(out["report"]["healthy"], true, "{out}");
        fs::remove_file(r.join("parts/p/part.json")).unwrap();
        let ids = offered(r);
        let v = report(r).unwrap();
        assert_eq!(v["issues"][0]["repairs"][0]["params"][0]["required"], false);
        let out = fix(
            r,
            &[&ids["missing_part_index:recreate:part"]],
            Params::default(),
        );
        assert_eq!(out["report"]["healthy"], true);
        let list = listed(r, "p").unwrap();
        assert_eq!(
            list.features.iter().map(Id::as_str).collect::<Vec<_>>(),
            ["a", "b"]
        );
        // Removing a listed feature that's gone is the other way.
        fs::remove_file(r.join("parts/p/features/a.json")).unwrap();
        let ids = offered(r);
        fix(
            r,
            &[&ids["listed_feature_missing:remove:a"]],
            Params::default(),
        );
        assert_eq!(listed(r, "p").unwrap().features.len(), 1);
    }

    #[test]
    fn repairs_take_known_parameters_only() {
        let p = |v: Value| Params::from_json(v.as_object().unwrap());
        assert_eq!(p(json!({"unit": "cm"})).unwrap().unit, Some(Unit::Cm));
        assert_eq!(
            p(json!({"order": "a, b"})).unwrap().order.unwrap(),
            ["a", "b"]
        );
        assert_eq!(
            p(json!({"colour": "red"})).unwrap_err().code,
            Code::InvalidParam
        );
        assert_eq!(
            p(json!({"unit": "parsec"})).unwrap_err().code,
            Code::InvalidParam
        );
    }

    #[test]
    fn an_issues_details_join_its_report() {
        let i = issue(
            "parameter_unused",
            vec!["parameters.json".to_owned()],
            "m".to_owned(),
        )
        .with("scope", json!("project"));
        assert_eq!(
            i.to_json(),
            json!({"code": "parameter_unused", "severity": "warning",
                   "files": ["parameters.json"], "message": "m", "scope": "project"})
        );
    }

    #[test]
    fn parameters_nothing_reads_are_a_warning() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        call(
            &mut s,
            "param.set",
            json!({"scope": "project", "parameters": {"wall": "1 mm", "gap": "3 mm"}}),
        )
        .unwrap();
        call(
            &mut s,
            "param.set",
            json!({"part": "p", "parameters": {"r": "1 mm", "spare": "2 mm",
                                               "twice": "spare * 2"}}),
        )
        .unwrap();
        for (f, radius) in [("a", "r"), ("b", "wall")] {
            call(
                &mut s,
                "feature.edit",
                json!({"part": "p", "id": f, "params": {"radius": radius}}),
            )
            .unwrap();
        }
        drop(s);
        let unused = |r: &Path| -> Vec<Value> {
            diagnose(r)
                .into_iter()
                .filter(|i| i.code == "parameter_unused")
                .map(|i| i.to_json())
                .collect()
        };
        let found = unused(r);
        assert_eq!(found.len(), 2, "{found:?}");
        // The project's first, then each part's.
        assert_eq!(found[0]["severity"], "warning");
        assert_eq!(found[0]["files"], json!(["parameters.json"]));
        assert_eq!(found[0]["scope"], "project");
        assert_eq!(
            found[0]["parameters"],
            json!([{"name": "gap", "read_by": []}])
        );
        assert_eq!(found[1]["files"], json!(["parts/p/parameters.json"]));
        assert_eq!(found[1]["part"], "p");
        // Transitive: `spare` is read only by `twice`, which nothing reads.
        assert_eq!(
            found[1]["parameters"],
            json!([{"name": "spare", "read_by": ["twice"]},
                   {"name": "twice", "read_by": []}])
        );
        // No repair is offered: deleting is the author's call.
        assert!(!offered(r).keys().any(|k| k.starts_with("parameter_unused")));
        // A broken parameter nothing reads is still unused, with its error.
        w(
            r,
            "parts/p/parameters.json",
            &canonical::to_string(&json!({"format": 1, "kind": "ryucad.parameters",
                "parameters": {"r": "1 mm", "bad": "1 mm + 1 deg"}})),
        );
        let found = unused(r);
        assert_eq!(found[1]["parameters"][0]["name"], "bad");
        assert!(found[1]["parameters"][0]["error"].is_string(), "{found:?}");
        // A shadow is `parameter_shadows`'s, never unused, on either side.
        w(
            r,
            "parts/p/parameters.json",
            &canonical::to_string(&json!({"format": 1, "kind": "ryucad.parameters",
                "parameters": {"r": "1 mm", "gap": "2 mm"}})),
        );
        assert!(unused(r).is_empty(), "{:?}", unused(r));
    }

    #[test]
    fn an_explode_reads_its_assemblys_parameters() {
        let dir = healthy();
        let r = dir.path();
        let mut s = crate::session::Session::open(r).unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "asm", "kind": "assembly"}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "asm", "type": "instance", "id": "one", "of": "p"}),
        )
        .unwrap();
        call(
            &mut s,
            "param.set",
            json!({"part": "asm", "parameters": {"lift": "5 mm"}}),
        )
        .unwrap();
        drop(s);
        assert_eq!(
            codes(r),
            [(
                "parameter_unused",
                vec!["parts/asm/parameters.json".to_owned()]
            )]
        );
        w(
            r,
            "parts/asm/explodes/apart.json",
            &canonical::to_string(&json!({"format": 1, "kind": "ryucad.explode",
                "steps": [{"instances": ["one"], "translate": ["0 mm", "0 mm", "lift"]}]})),
        );
        assert!(codes(r).is_empty(), "{:?}", codes(r));
    }

    #[test]
    fn an_insert_behind_a_newer_release_is_a_warning_with_an_update() {
        use crate::doc::assembly::Rev;
        // Pinned at A, B official.
        let (dir, s) = crate::insert::tests::released_board();
        drop(s);
        let r = dir.path();
        let file = "parts/enclosure/features/pcb.json";
        let issues = diagnose(r);
        let i = issues
            .iter()
            .find(|i| i.code == "insert_behind")
            .unwrap_or_else(|| panic!("{:?}", codes(r)));
        assert_eq!(i.severity, "warning");
        assert_eq!(i.files, [file]);
        assert_eq!(i.details["insert"], "enclosure/pcb");
        assert_eq!(i.details["rev"], json!({"label": "A"}));
        assert_eq!(i.details["newest"], "B");
        let v = report(r).unwrap();
        let behind = v["issues"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["code"] == "insert_behind")
            .unwrap();
        let id = behind["repairs"][0]["id"].as_str().unwrap().to_owned();
        assert_eq!(
            id.split('@').next().unwrap(),
            format!("insert_behind:insert_update:{file}"),
            "{behind}"
        );
        fix(r, &[&id], Params::default());
        let s = crate::session::Session::open(r).unwrap();
        let f = s
            .project()
            .part(&Id::parse("enclosure", "part").unwrap())
            .unwrap()
            .features[&Id::parse("pcb", "feature").unwrap()]
            .clone()
            .unwrap();
        assert_eq!(f.insert().unwrap().rev, Rev::Label("B".into()));
        assert!(diagnose(r).iter().all(|i| i.code != "insert_behind"));
    }

    #[test]
    fn an_insert_whose_source_is_gone_is_not_found_with_no_repair() {
        let (dir, s) = crate::insert::tests::boarded();
        drop(s);
        let r = dir.path();
        fs::remove_dir_all(r.join("parts/pcb")).unwrap();
        let i = diagnose(r)
            .into_iter()
            .find(|i| i.code == "not_found")
            .unwrap_or_else(|| panic!("{:?}", codes(r)));
        assert_eq!(i.files, ["parts/enclosure/features/pcb.json"]);
        let v = report(r).unwrap();
        let gone = v["issues"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["code"] == "not_found")
            .unwrap();
        assert!(
            gone["repairs"].as_array().is_none_or(Vec::is_empty),
            "{gone}"
        );
    }
}
