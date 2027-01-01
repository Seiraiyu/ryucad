//! A project folder: finding it, loading it, and writing its files.
//!
//! ```text
//! ryucad.json
//! ryupdm.json                       (optional: ryupdm's settings)
//! materials.json                    (optional: the material library)
//! parameters.json                   (optional: the project's parameters)
//! parts/<part>/part.json
//! parts/<part>/parameters.json      (optional)
//! parts/<part>/properties.json      (optional: ryupdm's properties)
//! parts/<part>/features/<feature>.json
//! parts/<part>/views/<view>.json     (optional: named views)
//! parts/<part>/appearance.json      (optional: colours and opacities)
//! parts/<part>/manufacture.json      (optional: how it is made, ryucad 50.C)
//! parts/<asm>/explodes/<explode>.json (optional: exploded views)
//! parts/<asm>/motions/<motion>.json (optional: motions to sweep)
//! parts/<part>/drawings/<drawing>.json (optional: 2D drawings)
//! templates/<template>.json         (optional: drawing templates)
//! releases/<part>/<label>.json      (ryupdm's release records)
//! imports/<file>.step               (STEP files import features read)
//! fonts/<name>.ttf|.otf             (font files sketch texts read)
//! ```
//!
//! ryupdm's files are read and checked by ryupdm; here they are only
//! known, so they are tracked and hashed with the files they belong to.
//!
//! Loading never stops at a broken part or feature: the error is kept in
//! its place and the rest of the project stays usable. A file a merge left
//! with conflicts is broken in its place too (`merge_conflict`); a
//! conflicted manifest breaks every part, but the project still opens, so
//! the merge can be reported and resolved.

use super::canonical;
use super::files::{Feature, Manifest, ParametersFile, PartFile};
use super::id::Id;
use super::source::{Folder, Kind, Source, join};
use crate::error::{Code, Error, Result};
use crate::expr::Env;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const MANIFEST: &str = "ryucad.json";

/// The project's Git attributes file, beside its manifest: it registers
/// ryucad's drivers, and defines nothing ryucad builds.
pub const ATTRIBUTES: &str = ".gitattributes";

/// ryupdm's settings, beside the manifest. Nothing ryucad builds reads it.
pub const PDM_CONFIG: &str = "ryupdm.json";

/// The folder of ryupdm's release records, beside the manifest. Nothing
/// ryucad builds reads it.
pub const RELEASES: &str = "releases";

/// The folder of the STEP files the project's import features read,
/// beside the manifest.
pub const IMPORTS: &str = "imports";

/// The folder of the font files sketch texts read, beside the manifest
/// (plan 55.B): `fonts/<name>.ttf` or `fonts/<name>.otf`.
pub const FONTS: &str = "fonts";

/// Whether `path` is a project font's: `fonts/<name>.ttf` or `.otf`,
/// directly in the folder, `<name>` a plain file name on every platform:
/// no separator of any (`/`, `\`), no drive or stream (`:`), none of
/// Windows' other reserved characters and no control characters, so
/// joined to the project's folder it never leaves `fonts/` (#1972's
/// review).
pub fn is_font_path(path: &str) -> bool {
    path.strip_prefix("fonts/").is_some_and(|name| {
        !name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        }) && [".ttf", ".otf"]
            .iter()
            .any(|x| name.strip_suffix(x).is_some_and(|stem| !stem.is_empty()))
    })
}

/// A file under `imports/`, as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportFile {
    pub bytes: Arc<[u8]>,
    /// BLAKE3 of the bytes, 64 lowercase hex digits: what an import
    /// feature names it by.
    pub blake3: String,
}

impl ImportFile {
    pub fn new(bytes: impl Into<Arc<[u8]>>) -> ImportFile {
        let bytes = bytes.into();
        let blake3 = blake3::hash(&bytes).to_hex().to_string();
        ImportFile { bytes, blake3 }
    }
}

/// A project's drawing template, as read: its bytes (which define the
/// drawings naming it), and it, or why it can't be used.
#[derive(Clone, Debug)]
pub struct TemplateFile {
    pub bytes: Arc<[u8]>,
    pub template: Result<super::drawing_template::Template>,
}

/// The files at the project's root that a session tracks.
pub const ROOT_FILES: [&str; 9] = [
    MANIFEST,
    ATTRIBUTES,
    PDM_CONFIG,
    super::materials::MATERIALS,
    super::lock::LOCK,
    PARAMETERS,
    super::drawing_lint::DRAWING_LINT,
    super::hole_standards::HOLE_STANDARDS,
    super::components::COMPONENTS,
];

/// The folders below the project a revision holds whole.
pub const FOLDERS: [&str; 7] = [
    "parts",
    RELEASES,
    IMPORTS,
    FONTS,
    super::annotation::ANNOTATIONS,
    super::measure::MEASURES,
    super::drawing_template::TEMPLATES,
];

/// Whether `rel` (relative to a project) is one of the files its state
/// depends on, as a session lists them: the files at its root, files two
/// and three levels under `parts/`, files two levels under `releases/`,
/// and files under `imports/`, `fonts/`, `annotations/` and `templates/`.
pub fn project_file(rel: &str) -> bool {
    if ROOT_FILES.contains(&rel) {
        return true;
    }
    let mut parts = rel.split('/');
    match parts.next() {
        Some("parts") => matches!(parts.count(), 2 | 3),
        Some(RELEASES) => parts.count() == 2,
        Some(IMPORTS) => parts.count() == 1,
        Some(FONTS) => parts.count() == 1,
        Some(super::annotation::ANNOTATIONS) => parts.count() == 1,
        Some(super::measure::MEASURES) => parts.count() == 1,
        Some(super::drawing_template::TEMPLATES) => parts.count() == 1,
        _ => false,
    }
}

/// The tag of the piece of a part's revision holding the project
/// parameters it reads.
pub const PROJECT_PARAMETERS_TAG: &str = "ryucad.project_parameters";

pub use ryu_doc::files::CONFLICTS;

#[derive(Clone, Debug)]
pub struct Project {
    pub root: PathBuf,
    pub manifest: Manifest,
    pub parts: BTreeMap<Id, Part>,
    /// The files under `imports/`, by path relative to the root.
    pub imports: BTreeMap<String, ImportFile>,
    /// The files under `fonts/`, by path relative to the root.
    pub fonts: BTreeMap<String, ImportFile>,
    /// The project's drawing templates (`templates/<id>.json`), by ID.
    pub templates: BTreeMap<String, TemplateFile>,
    /// Entries under `parts/` and `imports/` that don't belong there, as
    /// paths relative to the root.
    pub unknown: Vec<String>,
    /// Why every part fails when the manifest holds merge conflicts: the
    /// manifest's other values are ours' as the merge left them.
    pub manifest_fault: Option<Error>,
    /// `ryucad.lock`, if the project has one, or why it can't be used.
    pub lock: Option<Result<super::lock::Lock>>,
    /// The root `parameters.json`, if the project has one, or why it can't
    /// be used: parameters every part and assembly may read.
    pub parameters: Option<Result<ParametersFile>>,
    /// The project parameters' values: the scope around every part's.
    pub env: Env,
    /// `ryucad.json` as read: every part's revision hashes it.
    manifest_bytes: Vec<u8>,
    /// `ryucad.lock` as read: the revision of every part placing another
    /// project's part hashes it.
    lock_bytes: Option<Vec<u8>>,
    /// The root `parameters.json` as read: a part reading a project
    /// parameter while it can't be read hashes it.
    parameters_bytes: Option<Vec<u8>>,
    /// `hole_standards.json`, if the project has one, or why it can't be
    /// used: the house standards and gap entries holes read.
    pub hole_standards: Option<Arc<Result<super::hole_standards::HoleStandards>>>,
    /// Its bytes as read: a part reading it while it can't be read hashes
    /// them.
    hole_standards_bytes: Option<Arc<[u8]>>,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub id: Id,
    /// The feature list, or why `part.json` can't be used.
    pub file: Result<PartFile>,
    /// `parameters.json`, if the part has one, or why it can't be used.
    pub parameters: Option<Result<ParametersFile>>,
    /// The parameters' values, which the features were evaluated with:
    /// the part's own, and the project's around them.
    pub env: Env,
    /// The project's hole standards, shared, as the part was loaded with.
    pub hole_standards: Option<Arc<Result<super::hole_standards::HoleStandards>>>,
    /// The project parameters it reads (its features, its own parameters
    /// and its explodes name them, and what those read in turn), by name.
    pub project_reads: BTreeSet<String>,
    /// Every feature file in `features/`, listed or not.
    pub features: BTreeMap<Id, Result<Feature>>,
    /// The parameters each feature file names, read from its text, so it
    /// is known even for a feature that doesn't evaluate.
    pub uses: BTreeMap<Id, BTreeSet<String>>,
    /// What each feature file that reads as JSON but doesn't load would do
    /// to the part's solids, read from its text.
    pub acts: BTreeMap<Id, super::files::Acts>,
    /// The files under `imports/` its listed import features read, by
    /// path, as they are (one a feature names but the project doesn't
    /// have isn't here).
    pub imports: BTreeMap<String, ImportFile>,
    /// The files under `fonts/` its listed sketches' texts read, by path,
    /// as they are (one a text names but the project doesn't have isn't
    /// here).
    pub fonts: BTreeMap<String, ImportFile>,
    /// Its named views, by ID, or why each can't be used. Nothing a
    /// rebuild makes reads them.
    pub views: BTreeMap<Id, Result<super::views::ViewFile>>,
    /// `appearance.json`, if the part has one, or why it can't be used.
    /// Nothing a rebuild makes reads it.
    pub appearance: Option<Result<super::appearance::AppearanceFile>>,
    /// `manufacture.json`, if the part has one, or why it can't be used
    /// (ryucad 50.C). Nothing a rebuild makes reads it.
    pub manufacture: Option<Result<super::manufacture::ManufactureFile>>,
    /// Its exploded views, by ID, or why each can't be used (in a part
    /// that isn't an assembly, `wrong_part_kind`). Nothing a rebuild makes
    /// reads them.
    pub explodes: BTreeMap<Id, Result<super::explode::ExplodeFile>>,
    /// The parameters each explode file names, by ID, read from its text,
    /// so it is known even for an explode that doesn't load
    /// (`doc::reads`).
    pub explode_uses: BTreeMap<Id, BTreeSet<String>>,
    /// Its motions, by ID, or why each can't be used (in a part that
    /// isn't an assembly, `wrong_part_kind`). Nothing a rebuild makes
    /// reads them.
    pub motions: BTreeMap<Id, Result<super::motion::MotionFile>>,
    /// The parameters each motion file names, by ID, read from its
    /// text (`doc::reads`).
    pub motion_uses: BTreeMap<Id, BTreeSet<String>>,
    /// Its drawings, by ID, or why each can't be used. Nothing a rebuild
    /// makes reads them.
    pub drawings: BTreeMap<Id, Result<super::drawing::DrawingFile>>,
    /// A hash of the bytes of `ryucad.json`, `part.json`, `parameters.json`,
    /// the listed feature files in order, the hashes of the files their
    /// imports and texts read, ryupdm's properties, the named views, the
    /// appearance, the explodes, the drawings and the project templates
    /// they name, the motions, and the project parameters it reads: it changes
    /// whenever anything that defines the part does.
    pub revision: String,
}

impl Part {
    /// The ordered feature IDs, empty when `part.json` is broken.
    pub fn order(&self) -> &[Id] {
        self.file.as_ref().map_or(&[], |f| &f.features)
    }

    /// Feature files that `part.json` doesn't list.
    pub fn orphans(&self) -> Vec<&Id> {
        let order = self.order();
        self.features
            .keys()
            .filter(|id| !order.contains(id))
            .collect()
    }
}

pub use crate::doc::source::plain;

/// The nearest folder at or above `start` that holds a `ryucad.json`. A
/// folder that has lost its manifest but still has parts is
/// `project_damaged`, not `project_not_found`.
pub fn find_root(start: &Path) -> Result<PathBuf> {
    match find_project(start)? {
        (root, false) => Ok(root),
        (root, true) => Err(Error::new(
            Code::ProjectDamaged,
            format!(
                "{} has parts but no {MANIFEST}; run `ryucad doctor` to repair it",
                root.display()
            ),
        )
        .with("path", &root)
        .with("repair", "ryucad doctor")),
    }
}

/// The project at or above `start`, and whether it is damaged (parts but
/// no manifest). The nearest folder with either wins.
pub fn find_project(start: &Path) -> Result<(PathBuf, bool)> {
    let start = plain(start.canonicalize().map_err(|e| Error::io(start, &e))?);
    for d in start.ancestors() {
        if d.join(MANIFEST).is_file() {
            return Ok((d.to_path_buf(), false));
        }
        if has_parts(d) {
            return Ok((d.to_path_buf(), true));
        }
    }
    Err(Error::new(
        Code::ProjectNotFound,
        format!(
            "no {MANIFEST} in {} or any folder above it; run `ryucad init` or pass -C <dir>",
            start.display()
        ),
    )
    .with("path", &start))
}

/// Whether `dir/parts` holds a ryucad part file.
fn has_parts(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir.join("parts")) else {
        return false;
    };
    entries.flatten().any(|e| {
        fs::read_to_string(e.path().join("part.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .is_some_and(|v| v["kind"] == "ryucad.part")
    })
}

pub fn part_dir(root: &Path, part: &Id) -> PathBuf {
    root.join("parts").join(part.as_str())
}

pub fn part_path(root: &Path, part: &Id) -> PathBuf {
    part_dir(root, part).join("part.json")
}

pub const PARAMETERS: &str = "parameters.json";

pub fn parameters_path(root: &Path, part: &Id) -> PathBuf {
    part_dir(root, part).join(PARAMETERS)
}

/// The project parameters `part` reads, from the files `src` holds as
/// they are written ([`project_reads`] over its listed features' and its
/// own parameters' names); files that don't read give nothing, and a
/// project whose parameters don't read has none to read.
pub fn reads_in(src: &dyn Source, part: &Id) -> BTreeSet<String> {
    let json = |at: &str| -> Option<Value> {
        let b = src.read(at).ok()??;
        canonical::parse(std::str::from_utf8(&b).ok()?).ok()
    };
    let Some(project) = json(PARAMETERS).and_then(|v| ParametersFile::from_json(&v).ok()) else {
        return BTreeSet::new();
    };
    let dir = join("parts", part.as_str());
    let mut names = BTreeSet::new();
    if let Some(list) = json(&join(&dir, "part.json")).and_then(|v| PartFile::from_json(&v).ok()) {
        for f in &list.features {
            if let Some(v) = json(&join(&join(&dir, "features"), &format!("{f}.json"))) {
                names.extend(super::files::feature_names(&v));
            }
        }
    }
    let own = json(&join(&dir, PARAMETERS))
        .and_then(|v| ParametersFile::from_json(&v).ok())
        .unwrap_or_default();
    names.extend(own.parameters.values().flat_map(|e| e.names()));
    project_reads(&project, |n| own.parameters.contains_key(n), &names)
}

/// The project's own `parameters.json`, beside the manifest.
pub fn project_parameters_path(root: &Path) -> PathBuf {
    root.join(PARAMETERS)
}

/// The project parameters that something naming `names` reads, closed
/// over what they read in turn: each name `own` (a part's own
/// parameters) doesn't have and `project` does, and each project
/// parameter those name. Names nobody has are left out.
pub fn project_reads<'a>(
    project: &ParametersFile,
    own: impl Fn(&str) -> bool,
    names: impl IntoIterator<Item = &'a String>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut todo: Vec<String> = names.into_iter().filter(|n| !own(n)).cloned().collect();
    while let Some(n) = todo.pop() {
        if let Some(e) = project.parameters.get(&n)
            && out.insert(n)
        {
            todo.extend(e.names());
        }
    }
    out
}

/// The project parameters a part's revision and content hash take besides
/// those it reads ([`project_reads`]): its own names (`own`) the project
/// also has. Shadowing is a fault (`parameter_shadows`), so the part's
/// revision must move when the project gains or loses one of its names.
pub fn shadowed<'a>(
    project: &ParametersFile,
    own: impl IntoIterator<Item = &'a String>,
) -> BTreeSet<String> {
    own.into_iter()
        .filter(|n| project.parameters.contains_key(*n))
        .cloned()
        .collect()
}

/// A part's ryupdm properties: one of the files that define the part, so
/// its revision covers them, though nothing ryucad builds reads them.
pub const PROPERTIES: &str = "properties.json";

pub fn properties_path(root: &Path, part: &Id) -> PathBuf {
    part_dir(root, part).join(PROPERTIES)
}

pub fn feature_path(root: &Path, part: &Id, feature: &Id) -> PathBuf {
    part_dir(root, part)
        .join("features")
        .join(format!("{feature}.json"))
}

pub use crate::doc::source::relative;

/// `merge_conflict` for the file at `at` if its JSON lists merge
/// conflicts, naming their pointers, and a feature's `type` where no
/// conflict is about it, so a failed feature can still say what it is.
pub fn conflicted(v: &Value, at: &str) -> Option<Error> {
    ryu_doc::files::conflicted_in(v, at, "ryucad")
}

pub use ryu_doc::files::without_conflicts;

/// The JSON file at `at` (relative to the root), read once: its bytes, if
/// it has any, and what they hold or why they can't be read (errors carry
/// that path; a file with merge conflicts is `merge_conflict`). The two are
/// of one look, so what is hashed of a file is what its error speaks of,
/// whatever Git writes there meanwhile (#2199).
fn look(src: &dyn Source, at: &str) -> (Option<Vec<u8>>, Result<Value>) {
    match src.read(at) {
        Ok(Some(bytes)) => {
            let v = parse(&bytes, at);
            (Some(bytes), v)
        }
        Ok(None) => (None, Err(missing(at))),
        Err(e) => (None, Err(e.with("path", at))),
    }
}

/// The JSON `bytes` hold, read from `at`; `merge_conflict` if it lists any.
fn parse(bytes: &[u8], at: &str) -> Result<Value> {
    let value = parse_raw(bytes, at)?;
    conflicted(&value, at).map_or(Ok(value), Err)
}

/// [`parse`], conflicts or not.
fn parse_raw(bytes: &[u8], at: &str) -> Result<Value> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        Error::new(Code::InvalidJson, format!("{at} is not UTF-8")).with("path", at)
    })?;
    canonical::parse(text).map_err(|e| e.with("path", at))
}

fn missing(at: &str) -> Error {
    Error::new(Code::NotFound, format!("{at} is missing")).with("path", at)
}

/// Reads and parses the JSON file at `at`, conflicts or not.
fn read_raw(src: &dyn Source, at: &str) -> Result<(Vec<u8>, Value)> {
    let bytes = src
        .read(at)
        .map_err(|e| e.with("path", at))?
        .ok_or_else(|| missing(at))?;
    let value = parse_raw(&bytes, at)?;
    Ok((bytes, value))
}

/// A file of a part's that can't be read, as its revision hashes it: its
/// path, and its bytes or why it has none.
struct Unread {
    at: String,
    bytes: Option<Vec<u8>>,
    why: String,
}

impl Unread {
    fn new(at: &str, bytes: Option<Vec<u8>>, e: &Error) -> Unread {
        Unread {
            at: at.to_owned(),
            bytes,
            why: e.message.clone(),
        }
    }
}

impl Project {
    /// Loads the project at `root`. Only a missing or broken manifest is an
    /// error; anything wrong inside a part is kept in that part.
    pub fn load(root: &Path) -> Result<Project> {
        Project::load_from(root, &Folder(root))
    }

    /// Loads the project whose files `src` holds, as if they were at
    /// `root`: the same project, faults and revisions as loading them from
    /// a folder.
    pub fn load_from(root: &Path, src: &dyn Source) -> Result<Project> {
        let begun = Begun::of(root, src)?;
        let listed = begun.entries.iter().map(|e| begun.load(src, e)).collect();
        begun.finish(root, listed)
    }

    /// [`Project::load_from`], its parts read side by side: the same
    /// project, faults and revisions, and the first error in the order the
    /// parts are listed. A session opens a project so (#238: the
    /// benchmark's 10,000 parts took most of a second on one thread).
    pub fn load_par<S: Source + Sync>(root: &Path, src: &S) -> Result<Project> {
        use rayon::prelude::*;
        let begun = Begun::of(root, src)?;
        let listed = begun
            .entries
            .par_iter()
            .map(|e| begun.load(src, e))
            .collect();
        begun.finish(root, listed)
    }

    /// Brings the project up to date after the files at `changed` (paths
    /// relative to the root, with `/`) changed, appeared or went: only the
    /// parts they lie in are read again, unless the manifest or anything
    /// outside a part changed. Leaves the project as [`Project::load`]
    /// would.
    pub fn reload(&mut self, changed: &[String]) -> Result<()> {
        let root = self.root.clone();
        self.reload_from(&Folder(&root), changed)
    }

    /// [`Project::reload`], reading through `src`, which must hold the
    /// project's files as they are now: a session reads the bytes it has
    /// just checked, rather than every file of a changed part again.
    pub fn reload_from(&mut self, src: &dyn Source, changed: &[String]) -> Result<()> {
        let mut ids = BTreeSet::new();
        let mut imported = BTreeSet::new();
        let mut fonted = BTreeSet::new();
        for path in changed {
            // An imported file defines the parts whose features read it.
            if path.starts_with(&format!("{IMPORTS}/"))
                && super::import::is_import_path(path)
                && !self.unknown.contains(path)
            {
                match src.read(path)? {
                    Some(bytes) => {
                        self.imports.insert(path.clone(), ImportFile::new(bytes));
                    }
                    None => {
                        self.imports.remove(path);
                    }
                }
                imported.insert(path.as_str());
                continue;
            }
            // A font file defines the parts whose texts read it.
            if path.starts_with(&format!("{FONTS}/"))
                && is_font_path(path)
                && !self.unknown.contains(path)
            {
                match src.read(path)? {
                    Some(bytes) => {
                        self.fonts.insert(path.clone(), ImportFile::new(bytes));
                    }
                    None => {
                        self.fonts.remove(path);
                    }
                }
                fonted.insert(path.as_str());
                continue;
            }
            let mut parts = path.split('/');
            let in_part = match (parts.next(), parts.next(), parts.next()) {
                (Some("parts"), Some(name), Some(_)) => Id::parse(name, "part").ok(),
                _ => None,
            };
            match in_part {
                Some(id) => ids.insert(id),
                // Git's attributes, ryupdm's settings and its release
                // records, the material library and annotations define
                // nothing ryucad builds.
                None if path == ATTRIBUTES
                    || path == PDM_CONFIG
                    || path == super::materials::MATERIALS
                    || path == super::drawing_lint::DRAWING_LINT
                    || path.starts_with(&format!("{RELEASES}/"))
                    || path.starts_with(&format!("{}/", super::annotation::ANNOTATIONS))
                    || path.starts_with(&format!("{}/", super::measure::MEASURES)) =>
                {
                    continue;
                }
                None => {
                    *self = Project::load_from(&self.root, src)?;
                    return Ok(());
                }
            };
        }
        for (id, part) in &self.parts {
            let reads = |f: &Feature| {
                f.read_file()
                    .is_some_and(|r| imported.contains(r.path.as_str()))
            };
            let texts = |f: &Feature| f.fonts_read().iter().any(|p| fonted.contains(p));
            if part
                .features
                .values()
                .flatten()
                .any(|f| reads(f) || texts(f))
            {
                ids.insert(id.clone());
            }
        }
        for id in ids {
            // A part's own entries sit together, where its name sorts.
            let mine = format!("parts/{id}/");
            self.unknown.retain(|u| !u.starts_with(&mine));
            let at = self
                .unknown
                .iter()
                .position(|u| u.split('/').nth(1).is_some_and(|n| n > id.as_str()))
                .unwrap_or(self.unknown.len());
            // Asked of the source, not the disk: a capture session's files
            // decide which parts it has (plan 31.B).
            if src.is_dir(&format!("parts/{id}"))? {
                let mut unknown = Vec::new();
                let part = self.load_again(src, &id, &mut unknown, None)?;
                self.parts.insert(id, part);
                self.unknown.splice(at..at, unknown);
            } else {
                self.parts.remove(&id);
            }
        }
        Ok(())
    }

    /// Part `id` as `src` has it now, over the rest of this project.
    fn load_again(
        &self,
        src: &dyn Source,
        id: &Id,
        unknown: &mut Vec<String>,
        kept: Option<&mut Pieces>,
    ) -> Result<Part> {
        let scope = Scope {
            file: self.parameters.clone(),
            env: self.env.clone(),
            bytes: self.parameters_bytes.clone(),
            standards: self.hole_standards.clone(),
            standards_bytes: self.hole_standards_bytes.clone(),
        };
        load_part(
            src,
            &self.manifest,
            self.manifest_fault.as_ref(),
            &self.manifest_bytes,
            self.lock_bytes.as_deref(),
            &scope,
            &self.imports,
            &self.fonts,
            &self.templates,
            id.clone(),
            unknown,
            kept,
        )
    }

    /// What part `id`'s revision hashes, read from `src`, for
    /// [`Project::grow`]: `None` unless `src` has the part as this project
    /// does, every one of its features an instance or a mate that reads.
    pub fn pieces(&self, src: &dyn Source, id: &Id) -> Option<Pieces> {
        let mut pieces = Pieces::default();
        let part = self.load_again(src, id, &mut Vec::new(), Some(&mut pieces));
        let part = part.ok()?;
        let plain = part.file.is_ok()
            && part
                .features
                .values()
                .all(|f| matches!(f, Ok(Feature::Instance(_) | Feature::Mate(_))));
        let same =
            self.part(id).ok()?.revision == part.revision && pieces.revision() == part.revision;
        (plain && same).then_some(pieces)
    }

    /// Takes in feature `fid`, whose new file holds `bytes`, listed last in
    /// part `id`, whose list now holds `list` with item numbers `items`:
    /// the part [`Project::reload_from`] would load from those files, its
    /// revision included, without reading its other features again (#1931).
    /// `pieces` are the part's ([`Project::pieces`]) and move with it.
    /// `false`, with nothing changed, for a feature that changes more of
    /// the part than its own entry: one that isn't an instance or a mate,
    /// reads a parameter or places another project's part, or one the part
    /// already has a file for.
    pub fn grow(
        &mut self,
        id: &Id,
        pieces: &mut Pieces,
        (fid, bytes): (&Id, &[u8]),
        list: &[u8],
        items: super::files::Items,
    ) -> bool {
        let unit = self.manifest.default_unit;
        let Some(part) = self.parts.get_mut(id) else {
            return false;
        };
        let Ok(file) = &mut part.file else {
            return false;
        };
        let Ok(v) = parse(bytes, fid.as_str()) else {
            return false;
        };
        if !super::files::feature_names(&v).is_empty() || part.features.contains_key(fid) {
            return false;
        }
        let feature = match Feature::from_json(&v, unit, &part.env) {
            Ok(f @ Feature::Mate(_)) => f,
            Ok(Feature::Instance(i)) if i.rev.project().is_none() => Feature::Instance(i),
            _ => return false,
        };
        file.features.push(fid.clone());
        file.items = items;
        part.features.insert(fid.clone(), Ok(feature));
        part.uses.insert(fid.clone(), BTreeSet::new());
        pieces.0[LIST_PIECE].clear();
        pieces.piece(LIST_PIECE, list);
        pieces.piece(FEATURE_PIECES, fid.as_str().as_bytes());
        pieces.piece(FEATURE_PIECES, bytes);
        part.revision = pieces.revision();
        true
    }

    pub fn part(&self, id: &Id) -> Result<&Part> {
        self.parts
            .get(id)
            .ok_or_else(|| Error::new(Code::NotFound, format!("no part {id}")).with("part", id))
    }
}

/// `ryucad.lock` and its bytes, if the project has one: a lock that can't
/// be read is `lock_invalid`, naming why.
#[allow(clippy::type_complexity)]
fn load_lock(src: &dyn Source) -> Result<(Option<Result<super::lock::Lock>>, Option<Vec<u8>>)> {
    use super::lock::{CadLock, LOCK, Lock};
    let Some(bytes) = src.read(LOCK).map_err(|e| e.with("path", LOCK))? else {
        return Ok((None, None));
    };
    let lock = std::str::from_utf8(&bytes)
        .map_err(|_| Error::new(Code::InvalidJson, format!("{LOCK} is not UTF-8")))
        .and_then(canonical::parse)
        .and_then(|v| match conflicted(&v, LOCK) {
            Some(e) => Err(e),
            None => Lock::from_json(&v),
        })
        .map_err(|e| {
            let code = match e.code {
                Code::MergeConflict | Code::FormatTooNew => e.code,
                _ => Code::LockInvalid,
            };
            Error::new(code, format!("{LOCK} can't be read: {}", e.message))
                .with("path", LOCK)
                .with("reason", e.details)
        });
    Ok((Some(lock), Some(bytes)))
}

/// The project's parameters, the scope around every part's.
struct Scope {
    file: Option<Result<ParametersFile>>,
    env: Env,
    bytes: Option<Vec<u8>>,
    /// The project's hole standards (`hole_standards.json`), read with it.
    standards: Option<Arc<Result<super::hole_standards::HoleStandards>>>,
    standards_bytes: Option<Arc<[u8]>>,
}

/// The root `parameters.json`, if the project has one: a file that can't
/// be read fails every name a part reads from it, naming the file.
fn load_scope(src: &dyn Source) -> Result<Scope> {
    let (standards, standards_bytes) = match super::hole_standards::read(src)? {
        Some((bytes, parsed)) => (Some(Arc::new(parsed)), Some(Arc::from(bytes))),
        None => (None, None),
    };
    let Some(bytes) = src
        .read(PARAMETERS)
        .map_err(|e| e.with("path", PARAMETERS))?
    else {
        return Ok(Scope {
            file: None,
            env: Env::empty(),
            bytes: None,
            standards,
            standards_bytes,
        });
    };
    let file = parse(&bytes, PARAMETERS)
        .and_then(|v| ParametersFile::from_json(&v).map_err(|e| e.with("path", PARAMETERS)));
    let env = match &file {
        Ok(f) => f.env(),
        Err(e) => Env::broken(e.clone().with("parameters", PARAMETERS)),
    };
    Ok(Scope {
        file: Some(file),
        env,
        bytes: Some(bytes),
        standards,
        standards_bytes,
    })
}

/// The files under `imports/`, by path; anything else there is unknown.
fn load_imports(
    src: &dyn Source,
    unknown: &mut Vec<String>,
) -> Result<BTreeMap<String, ImportFile>> {
    let mut out = BTreeMap::new();
    for (name, kind) in src.list(IMPORTS)? {
        let at = join(IMPORTS, &name);
        // Only a file is read: a link to a device (`/dev/zero`) would
        // never end (#1972's review).
        if kind != Kind::File || !super::import::is_import_path(&at) {
            unknown.push(at);
            continue;
        }
        match src.read_shared(&at)? {
            Some(bytes) => {
                out.insert(at, ImportFile::new(bytes));
            }
            None => unknown.push(at),
        }
    }
    Ok(out)
}

/// The files under `fonts/`, by path; anything else there is unknown.
fn load_fonts(src: &dyn Source, unknown: &mut Vec<String>) -> Result<BTreeMap<String, ImportFile>> {
    let mut out = BTreeMap::new();
    for (name, kind) in src.list(FONTS)? {
        let at = join(FONTS, &name);
        // Only a file is read: a link to a device (`/dev/zero`) would
        // never end (#1972's review).
        if kind != Kind::File || !is_font_path(&at) {
            unknown.push(at);
            continue;
        }
        match src.read_shared(&at)? {
            Some(bytes) => {
                out.insert(at, ImportFile::new(bytes));
            }
            None => unknown.push(at),
        }
    }
    Ok(out)
}

/// The project's drawing templates, by ID; anything else under
/// `templates/` is unknown.
fn load_templates(
    src: &dyn Source,
    unknown: &mut Vec<String>,
) -> Result<BTreeMap<String, TemplateFile>> {
    use super::drawing_template::{TEMPLATES, Template, check_id};
    let mut out = BTreeMap::new();
    for (name, kind) in src.list(TEMPLATES)? {
        let at = join(TEMPLATES, &name);
        let id = name
            .strip_suffix(".json")
            .and_then(|stem| check_id(stem).ok());
        match id {
            Some(id) if kind == Kind::File => {
                let (bytes, read) = look(src, &at);
                let bytes: Arc<[u8]> = bytes.unwrap_or_default().into();
                let template = read
                    .and_then(|v| Template::from_json(&v))
                    .map_err(|e| e.with("path", &at));
                out.insert(id.as_str().to_owned(), TemplateFile { bytes, template });
            }
            _ => unknown.push(at),
        }
    }
    Ok(out)
}

/// What an entry of `parts/` loads as: a part and the unknown files in
/// its folder, or an unknown entry.
enum Listed {
    Part(Box<Result<Part>>, Vec<String>),
    Unknown(String),
}

/// What loading a project reads before its parts, and the entries of
/// `parts/` to load.
struct Begun {
    manifest: Manifest,
    manifest_fault: Option<Error>,
    manifest_bytes: Vec<u8>,
    unknown: Vec<String>,
    imports: BTreeMap<String, ImportFile>,
    fonts: BTreeMap<String, ImportFile>,
    templates: BTreeMap<String, TemplateFile>,
    lock: Option<Result<super::lock::Lock>>,
    lock_bytes: Option<Vec<u8>>,
    scope: Scope,
    entries: Vec<(String, Kind)>,
}

impl Begun {
    fn of(root: &Path, src: &dyn Source) -> Result<Begun> {
        let (manifest_bytes, v) = read_raw(src, MANIFEST).map_err(|e| {
            if e.code == Code::NotFound {
                Error::new(
                    Code::ProjectNotFound,
                    format!("no {MANIFEST} in {}", root.display()),
                )
                .with("path", root)
            } else {
                e
            }
        })?;
        let manifest_fault = conflicted(&v, MANIFEST);
        let manifest = Manifest::from_json(&without_conflicts(&v)).map_err(|e| {
            manifest_fault
                .clone()
                .unwrap_or_else(|| e.with("path", MANIFEST))
        })?;
        let mut unknown = Vec::new();
        let imports = load_imports(src, &mut unknown)?;
        let fonts = load_fonts(src, &mut unknown)?;
        let templates = load_templates(src, &mut unknown)?;
        let (lock, lock_bytes) = load_lock(src)?;
        let scope = load_scope(src)?;
        let entries = src.list("parts")?;
        Ok(Begun {
            manifest,
            manifest_fault,
            manifest_bytes,
            unknown,
            imports,
            fonts,
            templates,
            lock,
            lock_bytes,
            scope,
            entries,
        })
    }

    /// The entry `name` of `parts/` loaded.
    fn load(&self, src: &dyn Source, (name, kind): &(String, Kind)) -> Listed {
        match Id::parse(name, "part") {
            Ok(id) if *kind == Kind::Dir => {
                let mut unknown = Vec::new();
                let part = load_part(
                    src,
                    &self.manifest,
                    self.manifest_fault.as_ref(),
                    &self.manifest_bytes,
                    self.lock_bytes.as_deref(),
                    &self.scope,
                    &self.imports,
                    &self.fonts,
                    &self.templates,
                    id,
                    &mut unknown,
                    None,
                );
                Listed::Part(Box::new(part), unknown)
            }
            _ => Listed::Unknown(join("parts", name)),
        }
    }

    /// The project, from its parts as `load` listed them in order.
    fn finish(self, root: &Path, listed: Vec<Listed>) -> Result<Project> {
        let mut unknown = self.unknown;
        let mut parts = BTreeMap::new();
        for l in listed {
            match l {
                Listed::Part(part, more) => {
                    let part = (*part)?;
                    unknown.extend(more);
                    parts.insert(part.id.clone(), part);
                }
                Listed::Unknown(path) => unknown.push(path),
            }
        }
        Ok(Project {
            root: root.to_path_buf(),
            manifest: self.manifest,
            parts,
            imports: self.imports,
            fonts: self.fonts,
            templates: self.templates,
            unknown,
            manifest_fault: self.manifest_fault,
            lock: self.lock,
            parameters: self.scope.file,
            env: self.scope.env,
            manifest_bytes: self.manifest_bytes,
            lock_bytes: self.lock_bytes,
            parameters_bytes: self.scope.bytes,
            hole_standards: self.scope.standards,
            hole_standards_bytes: self.scope.standards_bytes,
        })
    }
}

/// Where a part's revision hash takes each piece ([`Pieces`]).
const MANIFEST_PIECE: usize = 0;
const LIST_PIECE: usize = 1;
const OWN_PIECES: usize = 2;
const FEATURE_PIECES: usize = 3;
const LATER_PIECES: usize = 4;

/// What a part's revision hashes, in order: the manifest, `part.json`, the
/// part's parameters, its listed features, and everything after them. Kept
/// by a session appending features to one assembly thousands of times
/// ([`Project::grow`]), so an append reads and parses only what it adds
/// (issue #1931).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pieces([Vec<u8>; 5]);

impl Pieces {
    /// The revision of the part these are the pieces of.
    pub fn revision(&self) -> String {
        let mut h = blake3::Hasher::new();
        for p in &self.0 {
            h.update(p);
        }
        h.finalize().to_hex()[..32].to_owned()
    }

    fn piece(&mut self, at: usize, bytes: &[u8]) {
        self.0[at].extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.0[at].extend_from_slice(bytes);
    }
}

/// A part's revision as [`load_part`] hashes it, its pieces kept if asked.
struct Hashed<'a> {
    h: blake3::Hasher,
    kept: Option<&'a mut Pieces>,
    at: usize,
}

impl Hashed<'_> {
    fn piece(&mut self, bytes: &[u8]) {
        self.h.update(&(bytes.len() as u64).to_le_bytes());
        self.h.update(bytes);
        if let Some(k) = &mut self.kept {
            k.piece(self.at, bytes);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn load_part(
    src: &dyn Source,
    manifest: &Manifest,
    manifest_fault: Option<&Error>,
    manifest_bytes: &[u8],
    lock_bytes: Option<&[u8]>,
    scope: &Scope,
    imports: &BTreeMap<String, ImportFile>,
    fonts: &BTreeMap<String, ImportFile>,
    templates: &BTreeMap<String, TemplateFile>,
    id: Id,
    unknown: &mut Vec<String>,
    kept: Option<&mut Pieces>,
) -> Result<Part> {
    let dir = join("parts", id.as_str());
    // Each piece is length-prefixed, so no two sets of files hash alike.
    let mut hasher = Hashed {
        h: blake3::Hasher::new(),
        kept,
        at: MANIFEST_PIECE,
    };
    let piece = |h: &mut Hashed<'_>, bytes: &[u8]| h.piece(bytes);
    piece(&mut hasher, manifest_bytes);
    hasher.at = LIST_PIECE;
    // The files that can't be read, hashed last (#2199).
    let unread = std::cell::RefCell::new(Vec::new());
    let read_own = |at: &str| -> Result<(Vec<u8>, Value)> {
        match look(src, at) {
            (bytes, Ok(v)) => Ok((bytes.unwrap_or_default(), v)),
            (bytes, Err(e)) => {
                unread.borrow_mut().push(Unread::new(at, bytes, &e));
                Err(e)
            }
        }
    };
    let part_at = join(&dir, "part.json");
    let file = read_own(&part_at).and_then(|(bytes, v)| {
        piece(&mut hasher, &bytes);
        PartFile::from_json(&v).map_err(|e| e.with("path", &part_at))
    });
    hasher.at = OWN_PIECES;
    let mut has_parameters = false;
    let mut has_properties = false;
    let mut has_appearance = false;
    let mut has_manufacture = false;
    for (name, kind) in src.list(&dir)? {
        match name.as_str() {
            "part.json" | "features" => {}
            super::views::VIEWS if kind == Kind::Dir => {}
            super::explode::EXPLODES if kind == Kind::Dir => {}
            super::motion::MOTIONS if kind == Kind::Dir => {}
            super::drawing::DRAWINGS if kind == Kind::Dir => {}
            super::appearance::APPEARANCE if kind == Kind::File => has_appearance = true,
            super::manufacture::MANUFACTURE if kind == Kind::File => has_manufacture = true,
            PARAMETERS => has_parameters = kind == Kind::File,
            PROPERTIES => has_properties = kind == Kind::File,
            _ => unknown.push(join(&dir, &name)),
        }
    }
    let params_at = join(&dir, PARAMETERS);
    let parameters = has_parameters.then(|| {
        read_own(&params_at).and_then(|(bytes, v)| {
            // Tagged, so a part with an empty parameters file and one
            // with none hash apart; a part with none hashes as before.
            piece(&mut hasher, PARAMETERS.as_bytes());
            piece(&mut hasher, &bytes);
            ParametersFile::from_json(&v).map_err(|e| e.with("path", &params_at))
        })
    });
    // The project's parameters are the scope around the part's.
    let env = match &parameters {
        None => scope.env.clone(),
        Some(Ok(p)) => Env::within(&p.parameters, &scope.env),
        // Features that read a parameter fail with this, naming the file.
        Some(Err(e)) => Env::broken(e.clone().with("parameters", &params_at)),
    };
    let mut features = BTreeMap::new();
    let mut uses = BTreeMap::new();
    let mut acts = BTreeMap::new();
    let mut bytes_of = BTreeMap::new();
    let mut broken = BTreeMap::new();
    let features_dir = join(&dir, "features");
    for (name, kind) in src.list(&features_dir)? {
        let at = join(&features_dir, &name);
        let fid = name
            .strip_suffix(".json")
            .and_then(|stem| Id::parse(stem, "feature").ok());
        match fid {
            Some(fid) if kind == Kind::File => {
                let (bytes, read) = look(src, &at);
                match (&read, bytes) {
                    (Ok(_), bytes) => {
                        bytes_of.insert(fid.clone(), bytes.unwrap_or_default());
                    }
                    // Hashed below, if the part lists it.
                    (Err(e), bytes) => {
                        broken.insert(fid.clone(), Unread::new(&at, bytes, e));
                    }
                }
                let feature = read.and_then(|v| {
                    uses.insert(fid.clone(), super::files::feature_names(&v));
                    Feature::from_json(&v, manifest.default_unit, &env).map_err(|e| {
                        acts.insert(fid.clone(), super::files::feature_acts(&v));
                        e.with("path", &at)
                    })
                });
                features.insert(fid, feature);
            }
            _ => unknown.push(at),
        }
    }
    hasher.at = FEATURE_PIECES;
    if let Ok(f) = &file {
        for fid in &f.features {
            // A listed feature with no file is an error in its place.
            match bytes_of.get(fid) {
                Some(bytes) => {
                    piece(&mut hasher, fid.as_str().as_bytes());
                    piece(&mut hasher, bytes);
                }
                None => {
                    let at = join(&features_dir, &format!("{fid}.json"));
                    let gone = || Unread::new(&at, None, &missing(&at));
                    unread
                        .borrow_mut()
                        .push(broken.remove(fid).unwrap_or_else(gone));
                    features
                        .entry(fid.clone())
                        .or_insert_with(|| Err(missing(&at)));
                }
            }
        }
    }
    hasher.at = LATER_PIECES;
    // The files the listed imports read, as they are: a feature names its
    // file only by the hash it was written against, and a file replaced
    // by hand must rebuild the part. Tagged, so a part with no import
    // hashes as before.
    let mut read = BTreeMap::new();
    if let Ok(f) = &file {
        for fid in &f.features {
            // An import's STEP file, a board blank's PCBA document.
            if let Some(Ok(feature)) = features.get(fid)
                && let Some(file) = feature.read_file()
            {
                let found = imports.get(&file.path);
                if let Some(found) = found {
                    read.insert(file.path.clone(), found.clone());
                }
                let now = found.map_or("missing", |f| f.blake3.as_str());
                piece(&mut hasher, IMPORTS.as_bytes());
                piece(&mut hasher, file.path.as_bytes());
                piece(&mut hasher, now.as_bytes());
            }
        }
    }
    // The font files the listed sketches' texts read, as they are: a text
    // names its file by the hash it was written against, and a file
    // replaced by hand must rebuild the part. Tagged, so a part with no
    // text in a project font hashes as before.
    let mut fonts_read = BTreeMap::new();
    if let Ok(f) = &file {
        for fid in &f.features {
            if let Some(Ok(feature)) = features.get(fid) {
                for path in feature.fonts_read() {
                    let found = fonts.get(path);
                    if let Some(found) = found {
                        fonts_read.insert(path.to_owned(), found.clone());
                    }
                    let now = found.map_or("missing", |f| f.blake3.as_str());
                    piece(&mut hasher, FONTS.as_bytes());
                    piece(&mut hasher, path.as_bytes());
                    piece(&mut hasher, now.as_bytes());
                }
            }
        }
    }
    // The lock says which commit another project's labels read, so it
    // defines a part placing one: tagged, so a part placing none hashes as
    // before.
    if let Ok(f) = &file {
        let foreign = f.features.iter().any(|fid| {
            matches!(features.get(fid), Some(Ok(Feature::Instance(i))) if i.rev.project().is_some())
        });
        if foreign {
            piece(&mut hasher, super::lock::LOCK.as_bytes());
            piece(&mut hasher, lock_bytes.unwrap_or_default());
        }
    }
    // ryupdm's properties: their bytes as they are, tagged like the
    // parameters, so a part without them hashes as before. Reading them is
    // ryupdm's business.
    if has_properties {
        let at = join(&dir, PROPERTIES);
        if let Some(bytes) = src.read(&at).map_err(|e| e.with("path", &at))? {
            piece(&mut hasher, PROPERTIES.as_bytes());
            piece(&mut hasher, &bytes);
        }
    }
    // Named views, by ID: tagged, so a part without them hashes as
    // before.
    let mut views = BTreeMap::new();
    let mut tagged = false;
    let views_dir = join(&dir, super::views::VIEWS);
    for (name, kind) in src.list(&views_dir)? {
        let at = join(&views_dir, &name);
        let vid = name
            .strip_suffix(".json")
            .and_then(|stem| Id::parse(stem, "view").ok());
        match vid {
            Some(vid) if kind == Kind::File => {
                let view = read_own(&at).and_then(|(bytes, v)| {
                    if !tagged {
                        piece(&mut hasher, super::views::VIEWS.as_bytes());
                        tagged = true;
                    }
                    piece(&mut hasher, vid.as_str().as_bytes());
                    piece(&mut hasher, &bytes);
                    super::views::check_id(vid.as_str())?;
                    super::views::ViewFile::from_json(&v)
                });
                views.insert(vid, view.map_err(|e| e.with("path", &at)));
            }
            _ => unknown.push(at),
        }
    }
    // The appearance, tagged like the parameters, so a part without one
    // hashes as before. An assembly's file colours occurrences only, a
    // part's never.
    let appearance_at = join(&dir, super::appearance::APPEARANCE);
    let appearance = has_appearance.then(|| {
        read_own(&appearance_at)
            .and_then(|(bytes, v)| {
                piece(&mut hasher, super::appearance::APPEARANCE.as_bytes());
                piece(&mut hasher, &bytes);
                let a = super::appearance::AppearanceFile::from_json(&v)?;
                if let Ok(f) = &file {
                    a.check_kind(f.kind == super::files::PartKind::Assembly)?;
                }
                Ok(a)
            })
            .map_err(|e| e.with("path", &appearance_at))
    });
    // How it is made (ryucad 50.C), tagged like the appearance, so a part
    // without one hashes as before.
    let manufacture_at = join(&dir, super::manufacture::MANUFACTURE);
    let manufacture = has_manufacture.then(|| {
        read_own(&manufacture_at)
            .and_then(|(bytes, v)| {
                piece(&mut hasher, super::manufacture::MANUFACTURE.as_bytes());
                piece(&mut hasher, &bytes);
                super::manufacture::ManufactureFile::from_json(&v)
            })
            .map_err(|e| e.with("path", &manufacture_at))
    });
    // Exploded views, by ID, after the appearance: tagged, so a part
    // without them hashes as before.
    let mut explodes = BTreeMap::new();
    let mut explode_uses = BTreeMap::new();
    let mut tagged = false;
    let explodes_dir = join(&dir, super::explode::EXPLODES);
    let assembly = file
        .as_ref()
        .ok()
        .map(|f| f.kind == super::files::PartKind::Assembly);
    for (name, kind) in src.list(&explodes_dir)? {
        let at = join(&explodes_dir, &name);
        let eid = name
            .strip_suffix(".json")
            .and_then(|stem| super::explode::check_id(stem).ok());
        match eid {
            Some(eid) if kind == Kind::File => {
                let explode = read_own(&at).and_then(|(bytes, v)| {
                    explode_uses.insert(eid.clone(), super::explode::names(&v));
                    if !tagged {
                        piece(&mut hasher, super::explode::EXPLODES.as_bytes());
                        tagged = true;
                    }
                    piece(&mut hasher, eid.as_str().as_bytes());
                    piece(&mut hasher, &bytes);
                    if assembly == Some(false) {
                        return Err(super::explode::not_an_assembly(id.as_str()));
                    }
                    super::explode::ExplodeFile::from_json(&v, manifest.default_unit, &env)
                });
                explodes.insert(eid, explode.map_err(|e| e.with("path", &at)));
            }
            _ => unknown.push(at),
        }
    }
    // Drawings, by ID, after the explodes, then the bytes of each project
    // template they name: tagged, so a part without drawings hashes as
    // before.
    let mut drawings = BTreeMap::new();
    let mut named: BTreeSet<String> = BTreeSet::new();
    let mut tagged = false;
    let drawings_dir = join(&dir, super::drawing::DRAWINGS);
    for (name, kind) in src.list(&drawings_dir)? {
        let at = join(&drawings_dir, &name);
        let did = name
            .strip_suffix(".json")
            .and_then(|stem| super::drawing::check_id(stem).ok());
        match did {
            Some(did) if kind == Kind::File => {
                let drawing = read_own(&at).and_then(|(bytes, v)| {
                    if !tagged {
                        piece(&mut hasher, super::drawing::TAG.as_bytes());
                        tagged = true;
                    }
                    piece(&mut hasher, did.as_str().as_bytes());
                    piece(&mut hasher, &bytes);
                    super::drawing::DrawingFile::from_json(&v)
                });
                if let Ok(d) = &drawing {
                    named.extend(d.templates().into_iter().map(str::to_owned));
                }
                drawings.insert(did, drawing.map_err(|e| e.with("path", &at)));
            }
            _ => unknown.push(at),
        }
    }
    // A sheet naming a built-in template names no file.
    for t in named
        .iter()
        .filter(|t| !super::drawing_template::builtin(t))
    {
        piece(&mut hasher, super::drawing_template::TEMPLATES.as_bytes());
        piece(&mut hasher, t.as_bytes());
        match templates.get(t) {
            Some(f) => piece(&mut hasher, &f.bytes),
            None => piece(&mut hasher, b"missing"),
        }
    }
    // Motions, by ID, after the drawings: tagged, so an assembly
    // without them hashes as before. Like explodes, they change no
    // geometry, so the release content hash never reads them.
    let mut motions = BTreeMap::new();
    let mut motion_uses = BTreeMap::new();
    let mut tagged = false;
    let motions_dir = join(&dir, super::motion::MOTIONS);
    for (name, kind) in src.list(&motions_dir)? {
        let at = join(&motions_dir, &name);
        let mid = name
            .strip_suffix(".json")
            .and_then(|stem| super::motion::check_id(stem).ok());
        match mid {
            Some(mid) if kind == Kind::File => {
                let motion = read_own(&at).and_then(|(bytes, v)| {
                    motion_uses.insert(mid.clone(), super::motion::names(&v));
                    if !tagged {
                        piece(&mut hasher, super::motion::MOTIONS.as_bytes());
                        tagged = true;
                    }
                    piece(&mut hasher, mid.as_str().as_bytes());
                    piece(&mut hasher, &bytes);
                    if assembly == Some(false) {
                        return Err(super::motion::not_an_assembly(id.as_str()));
                    }
                    super::motion::MotionFile::from_json(&v, manifest.default_unit, &env)
                });
                motions.insert(mid, motion.map_err(|e| e.with("path", &at)));
            }
            _ => unknown.push(at),
        }
    }
    // The project parameters it reads, and those its own shadow, last:
    // their text, tagged, so a part reading and shadowing none hashes as
    // before. While the project's file can't
    // be read, a part reading a name it lacks itself hashes that file.
    let own: BTreeSet<String> = match &parameters {
        Some(Ok(p)) => p.parameters.keys().cloned().collect(),
        _ => BTreeSet::new(),
    };
    let mut names: BTreeSet<String> = explode_uses.values().flatten().cloned().collect();
    names.extend(motion_uses.values().flatten().cloned());
    for fid in file.as_ref().map_or(&[][..], |f| &f.features[..]) {
        names.extend(uses.get(fid).into_iter().flatten().cloned());
    }
    if let Some(Ok(p)) = &parameters {
        names.extend(p.parameters.values().flat_map(|e| e.names()));
    }
    let mut project_reads = BTreeSet::new();
    match &scope.file {
        Some(Ok(project)) => {
            project_reads = self::project_reads(project, |n| own.contains(n), &names);
            // Its own names the project also has too, so a shadow moves it.
            let mut hashed = shadowed(project, &own);
            hashed.extend(project_reads.iter().cloned());
            if !hashed.is_empty() {
                piece(&mut hasher, PROJECT_PARAMETERS_TAG.as_bytes());
                for n in &hashed {
                    piece(&mut hasher, n.as_bytes());
                    piece(&mut hasher, project.parameters[n].text().as_bytes());
                }
            }
        }
        Some(Err(_)) if names.iter().any(|n| !own.contains(n)) => {
            piece(&mut hasher, PROJECT_PARAMETERS_TAG.as_bytes());
            piece(&mut hasher, scope.bytes.as_deref().unwrap_or_default());
        }
        _ => {}
    }
    // The hole standards its holes read, last and tagged, so a part whose
    // holes read none hashes as before: each entry's canonical text, or
    // "missing"; while the table can't be read, its bytes.
    let reads = super::hole_standards::reads(features.values().filter_map(|f| f.as_ref().ok()));
    if !reads.is_empty() {
        piece(&mut hasher, super::hole_standards::TAG.as_bytes());
        match scope.standards.as_deref() {
            Some(Err(_)) => piece(
                &mut hasher,
                scope.standards_bytes.as_deref().unwrap_or_default(),
            ),
            table => {
                for (kind, standard, size) in &reads {
                    piece(&mut hasher, kind.key().as_bytes());
                    piece(&mut hasher, standard.as_bytes());
                    piece(&mut hasher, size.as_bytes());
                    let entry = table
                        .and_then(|t| t.as_ref().ok())
                        .and_then(|t| t.entry_json(*kind, standard, size));
                    match entry {
                        Some(e) => piece(&mut hasher, super::canonical::to_string(&e).as_bytes()),
                        None => piece(&mut hasher, b"missing"),
                    }
                }
            }
        }
    }
    // What can't be read, by its bytes or why it has none, tagged, so a
    // part with none hashes as before. A file missing, unreadable and holding merge
    // conflicts are three states of the part: hashed alike, what was built
    // of the first was kept for the others, and a part built while Git had
    // a file away for a moment went on saying it was missing (#2199).
    // Hashed as its error saw it, never read again.
    for u in unread.into_inner() {
        piece(&mut hasher, b"unread");
        piece(&mut hasher, u.at.as_bytes());
        match &u.bytes {
            Some(bytes) => piece(&mut hasher, bytes),
            None => {
                piece(&mut hasher, b"");
                piece(&mut hasher, u.why.as_bytes());
            }
        }
    }
    let revision = hasher.h.finalize().to_hex()[..32].to_owned();
    // A conflicted manifest leaves no part usable.
    let file = match manifest_fault {
        Some(e) => Err(e.clone()),
        None => file,
    };
    Ok(Part {
        id,
        file,
        parameters,
        env,
        hole_standards: scope.standards.clone(),
        project_reads,
        features,
        uses,
        acts,
        imports: read,
        fonts: fonts_read,
        views,
        appearance,
        manufacture,
        explodes,
        explode_uses,
        motions,
        motion_uses,
        drawings,
        revision,
    })
}

pub use crate::doc::source::write_atomic;

/// Deletes a project file, then the folders above it that are left empty,
/// up to `parts/`.
pub fn remove_file(root: &Path, path: &Path) -> Result<()> {
    crate::doc::source::keep_found(path)?;
    fs::remove_file(path).map_err(|e| Error::io(path, &e))?;
    crate::doc::source::note_removed(path);
    let stop = root.join("parts");
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == stop || !d.starts_with(&stop) || fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
    Ok(())
}

/// Writes a JSON document in canonical form.
pub fn write_json(path: &Path, v: &Value) -> Result<()> {
    write_atomic(path, canonical::to_string(v))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_files_a_revision_holds() {
        for yes in [
            "ryucad.json",
            "ryupdm.json",
            "parts/p/part.json",
            "parts/p/features/f.json",
            "releases/p/A.json",
            "imports/x.step",
            "annotations/a.json",
            "templates/t.json",
        ] {
            assert!(project_file(yes), "{yes}");
        }
        for no in [
            "README",
            "parts/p",
            "parts/p/a/b/c.json",
            "releases/p",
            "imports/a/b",
        ] {
            assert!(!project_file(no), "{no}");
        }
        assert_eq!(
            FOLDERS,
            [
                "parts",
                "releases",
                "imports",
                "fonts",
                "annotations",
                "measures",
                "templates"
            ]
        );
    }

    use super::*;
    use crate::doc::files::{Placement, Primitive, PrimitiveType};
    use crate::units::{Quantity, Unit};

    fn id(s: &str) -> Id {
        Id::parse(s, "feature").unwrap()
    }

    /// A project with part `p` listing features `a` and `b`.
    fn sample() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_json(&root.join(MANIFEST), &Manifest::new(Unit::Mm).to_json()).unwrap();
        let p = id("p");
        write_json(
            &part_path(root, &p),
            &PartFile::new(vec![id("a"), id("b")]).to_json(),
        )
        .unwrap();
        for (f, r) in [("a", "1"), ("b", "2")] {
            let feature = Feature::Primitive(Primitive {
                align: None,
                ty: PrimitiveType::Sphere,
                params: [("radius".to_owned(), Quantity::parse(r, Unit::Mm).unwrap())].into(),
                placement: Placement::identity(Unit::Mm),
                combine: crate::doc::solid::Combine::NEW,
            });
            write_json(&feature_path(root, &p, &id(f)), &feature.to_json()).unwrap();
        }
        dir
    }

    #[test]
    fn loads_a_project() {
        let dir = sample();
        let project = Project::load(dir.path()).unwrap();
        assert_eq!(project.manifest.default_unit, Unit::Mm);
        let part = project.part(&id("p")).unwrap();
        assert_eq!(part.order(), [id("a"), id("b")]);
        assert_eq!(
            part.features[&id("b")]
                .as_ref()
                .unwrap()
                .primitive()
                .unwrap()
                .meters("radius"),
            0.002
        );
        assert!(part.orphans().is_empty());
        assert!(project.unknown.is_empty());
        assert_eq!(part.revision.len(), 32);
    }

    #[test]
    fn finds_the_root_from_below() {
        let dir = sample();
        let deep = dir.path().join("parts/p/features");
        assert_eq!(
            find_root(&deep).unwrap(),
            plain(dir.path().canonicalize().unwrap())
        );
        let elsewhere = tempfile::tempdir().unwrap();
        assert_eq!(
            find_root(elsewhere.path()).unwrap_err().code,
            Code::ProjectNotFound
        );
    }

    #[test]
    fn broken_files_stay_in_their_place() {
        let dir = sample();
        let root = dir.path();
        fs::write(feature_path(root, &id("p"), &id("a")), "{ nope").unwrap();
        fs::remove_file(feature_path(root, &id("p"), &id("b"))).unwrap();
        fs::write(root.join("parts/p/features/c.json"), "{}").unwrap();
        fs::write(root.join("parts/p/notes.txt"), "hi").unwrap();
        fs::create_dir_all(root.join("parts/Bad Name")).unwrap();
        let project = Project::load(root).unwrap();
        let part = project.part(&id("p")).unwrap();
        let a = part.features[&id("a")].as_ref().unwrap_err();
        assert_eq!(
            (a.code, a.details["path"].as_str()),
            (Code::InvalidJson, Some("parts/p/features/a.json"))
        );
        let b = part.features[&id("b")].as_ref().unwrap_err();
        assert_eq!(b.code, Code::NotFound);
        let c = part.features[&id("c")].as_ref().unwrap_err();
        assert_eq!(c.code, Code::InvalidDocument);
        assert_eq!(part.orphans(), [&id("c")]);
        assert_eq!(project.unknown, ["parts/Bad Name", "parts/p/notes.txt"]);
    }

    #[test]
    fn a_conflicted_file_fails_in_its_place() {
        let dir = sample();
        let root = dir.path();
        let a = feature_path(root, &id("p"), &id("a"));
        let mut v: Value = serde_json::from_str(&fs::read_to_string(&a).unwrap()).unwrap();
        v[CONFLICTS] = serde_json::json!({
            "/params/radius": {"base": "1 mm", "kind": "value", "ours": "1 mm", "theirs": "3 mm"},
            "/placement/x": {"kind": "value", "ours": [1, 0, 0], "theirs": [0, 1, 0]},
        });
        write_json(&a, &v).unwrap();
        let project = Project::load(root).unwrap();
        let part = project.part(&id("p")).unwrap();
        let e = part.features[&id("a")].as_ref().unwrap_err();
        assert_eq!(
            (e.code, e.details["path"].as_str()),
            (Code::MergeConflict, Some("parts/p/features/a.json"))
        );
        assert_eq!(
            e.details["pointers"],
            serde_json::json!(["/params/radius", "/placement/x"])
        );
        // Its type is still known, unless the conflict is about it.
        assert_eq!(e.details["type"], v["type"]);
        assert!(v["type"].is_string());
        let mut w = v.clone();
        w[CONFLICTS]["/type"] = serde_json::json!({"kind": "value"});
        assert!(
            conflicted(&w, "a.json")
                .unwrap()
                .details
                .get("type")
                .is_none()
        );
        assert!(part.features[&id("b")].is_ok());
        // A conflicted manifest fails every part, not the project.
        let mut m = Manifest::new(Unit::Mm).to_json();
        m[CONFLICTS] = serde_json::json!({
            "/default_unit": {"base": "mm", "kind": "value", "ours": "mm", "theirs": "in"},
        });
        write_json(&root.join(MANIFEST), &m).unwrap();
        let project = Project::load(root).unwrap();
        assert_eq!(project.manifest.default_unit, Unit::Mm);
        let e = project.part(&id("p")).unwrap().file.as_ref().unwrap_err();
        assert_eq!(
            (e.code, e.details["path"].as_str()),
            (Code::MergeConflict, Some(MANIFEST))
        );
        assert_eq!(
            format!("{:?}", Project::load_from(root, &all_files(root)).unwrap()),
            format!("{project:?}")
        );
    }

    /// Every file under `root`, by relative path.
    fn all_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut dirs = vec![root.to_path_buf()];
        while let Some(d) = dirs.pop() {
            for e in fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    dirs.push(p);
                } else {
                    out.insert(relative(root, &p), fs::read(&p).unwrap());
                }
            }
        }
        out
    }

    #[test]
    fn files_in_memory_load_as_the_folder_does() {
        let dir = sample();
        let root = dir.path();
        let same = || {
            let from = Project::load_from(root, &all_files(root)).unwrap();
            assert_eq!(
                format!("{from:?}"),
                format!("{:?}", Project::load(root).unwrap())
            );
        };
        same();
        // Faults stay in their places, with the same paths.
        fs::write(feature_path(root, &id("p"), &id("a")), "{ nope").unwrap();
        fs::write(root.join("parts/p/features/c.json"), "{}").unwrap();
        fs::write(root.join("parts/p/notes.txt"), "hi").unwrap();
        fs::write(root.join("parts/stray.json"), "{}").unwrap();
        fs::create_dir_all(root.join("parts/p/features/deeper")).unwrap();
        fs::write(root.join("parts/p/features/deeper/x.json"), "{}").unwrap();
        write_json(
            &parameters_path(root, &id("p")),
            &serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                                "parameters": {"r": "3 mm"}}),
        )
        .unwrap();
        same();
        fs::remove_file(root.join(MANIFEST)).unwrap();
        let e = Project::load_from(root, &all_files(root)).unwrap_err();
        assert_eq!(e.code, Code::ProjectNotFound);
    }

    #[test]
    fn reloading_what_changed_matches_a_fresh_load() {
        let dir = sample();
        let root = dir.path();
        let mut project = Project::load(root).unwrap();
        let same = |project: &Project| {
            assert_eq!(
                format!("{project:?}"),
                format!("{:?}", Project::load(root).unwrap())
            );
        };
        let feature = |r: &str| {
            Feature::Primitive(Primitive {
                align: None,
                ty: PrimitiveType::Sphere,
                params: [("radius".to_owned(), Quantity::parse(r, Unit::Mm).unwrap())].into(),
                placement: Placement::identity(Unit::Mm),
                combine: crate::doc::solid::Combine::NEW,
            })
            .to_json()
        };
        // An edit inside a part, a broken file and a stray one.
        write_json(&feature_path(root, &id("p"), &id("a")), &feature("5")).unwrap();
        fs::write(feature_path(root, &id("p"), &id("b")), "{ nope").unwrap();
        fs::write(root.join("parts/p/notes.txt"), "hi").unwrap();
        project
            .reload(&[
                "parts/p/features/a.json".into(),
                "parts/p/features/b.json".into(),
                "parts/p/notes.txt".into(),
            ])
            .unwrap();
        same(&project);
        // New parts either side of it, with strays of their own.
        for q in ["a", "q"] {
            write_json(&part_path(root, &id(q)), &PartFile::new(vec![]).to_json()).unwrap();
            fs::write(root.join(format!("parts/{q}/x.txt")), "x").unwrap();
            let changed = [format!("parts/{q}/part.json"), format!("parts/{q}/x.txt")];
            project.reload(&changed).unwrap();
            same(&project);
        }
        // A part that goes, then the manifest, which every part hashes.
        fs::remove_dir_all(root.join("parts/q")).unwrap();
        project
            .reload(&["parts/q/part.json".into(), "parts/q/x.txt".into()])
            .unwrap();
        same(&project);
        write_json(&root.join(MANIFEST), &Manifest::new(Unit::In).to_json()).unwrap();
        project.reload(&[MANIFEST.into()]).unwrap();
        same(&project);
        // A release record defines nothing a part is: nothing is read.
        fs::create_dir_all(root.join("releases/p")).unwrap();
        fs::write(root.join("releases/p/A.json"), "{}").unwrap();
        fs::remove_file(root.join(MANIFEST)).unwrap();
        let before = format!("{project:?}");
        project.reload(&["releases/p/A.json".into()]).unwrap();
        assert_eq!(format!("{project:?}"), before);
    }

    #[test]
    fn a_missing_or_newer_manifest_is_fatal() {
        let dir = sample();
        let root = dir.path();
        fs::write(
            root.join(MANIFEST),
            "{\"default_unit\": \"mm\", \"format\": 9, \"kind\": \"ryucad.project\"}",
        )
        .unwrap();
        let e = Project::load(root).unwrap_err();
        assert_eq!(
            (e.code, e.details["path"].as_str()),
            (Code::FormatTooNew, Some(MANIFEST))
        );
        fs::remove_file(root.join(MANIFEST)).unwrap();
        assert_eq!(Project::load(root).unwrap_err().code, Code::ProjectNotFound);
    }

    #[test]
    fn the_revision_follows_every_defining_byte() {
        let dir = sample();
        let root = dir.path();
        let rev = || {
            Project::load(root).unwrap().parts[&id("p")]
                .revision
                .clone()
        };
        let r0 = rev();
        assert_eq!(rev(), r0);
        let a = feature_path(root, &id("p"), &id("a"));
        let text = fs::read_to_string(&a).unwrap();
        fs::write(&a, text.replace("\"1 mm\"", "\"1.0 mm\"")).unwrap();
        let r1 = rev();
        assert_ne!(r1, r0);
        // An unlisted file doesn't define the part.
        fs::write(root.join("parts/p/features/z.json"), "{}").unwrap();
        assert_eq!(rev(), r1);
        fs::write(
            root.join(MANIFEST),
            Manifest::new(Unit::In).to_json().to_string(),
        )
        .unwrap();
        let r2 = rev();
        assert_ne!(r2, r1);
        // ryupdm's properties define the part; its settings don't.
        let props = properties_path(root, &id("p"));
        fs::write(&props, "{}").unwrap();
        let r3 = rev();
        assert_ne!(r3, r2);
        fs::write(&props, "{\"number\": \"1\"}").unwrap();
        assert_ne!(rev(), r3);
        fs::remove_file(&props).unwrap();
        assert_eq!(rev(), r2);
        fs::write(root.join(PDM_CONFIG), "{}").unwrap();
        assert_eq!(rev(), r2);
        let project = Project::load(root).unwrap();
        assert!(project.unknown.is_empty(), "{:?}", project.unknown);
    }

    /// #2199: a file that can't be read moves its part's revision with its
    /// bytes, and with whether it is there: what was built while it was
    /// missing isn't kept once it holds a conflict. A part whose files all
    /// read keeps the revision it always had.
    #[test]
    fn a_file_that_cant_be_read_moves_its_parts_revision() {
        let dir = sample();
        let root = dir.path();
        let rev = || {
            Project::load(root).unwrap().parts[&id("p")]
                .revision
                .clone()
        };
        let good = rev();
        assert_eq!(good, "8151a13dd793fb1805c6c5086bffb6b2");
        let conflict =
            |x: u8| format!(r#"{{"conflicts": {{"/params/x": {{"ours": {x}, "theirs": 2}}}}}}"#);
        let states = [
            None,
            Some("{".to_owned()),
            Some("[".to_owned()),
            Some(conflict(1)),
            Some(conflict(3)),
        ];
        fs::write(parameters_path(root, &id("p")), r#"{"parameters": {}}"#).unwrap();
        let with_parameters = rev();
        for (at, readable) in [
            (feature_path(root, &id("p"), &id("a")), &with_parameters),
            (part_path(root, &id("p")), &with_parameters),
            (parameters_path(root, &id("p")), &with_parameters),
        ] {
            let text = fs::read(&at).unwrap();
            let mut seen = BTreeSet::from([readable.clone()]);
            for state in &states {
                match state {
                    Some(t) => fs::write(&at, t).unwrap(),
                    None => fs::remove_file(&at).unwrap(),
                }
                let now = rev();
                assert_eq!(rev(), now);
                assert!(seen.insert(now), "{}: {state:?}", at.display());
            }
            fs::write(&at, text).unwrap();
            assert_eq!(rev(), *readable);
        }
        // An unlisted file doesn't define the part, read or not.
        fs::write(root.join("parts/p/features/z.json"), "{").unwrap();
        assert_eq!(rev(), with_parameters);
    }

    /// #2199: a file that Git writes back while its part loads, so that a
    /// folder lists without it, or a second look finds it changed, never
    /// leaves one state's error under another's revision: each file is
    /// looked at once.
    #[test]
    fn a_file_written_back_while_its_part_loads_hashes_as_its_error_saw_it() {
        /// The folder, where `at` isn't listed (`unlisted`), or is `first`
        /// at the first look and as it is on disk after it.
        struct Moving<'a> {
            root: &'a Path,
            at: &'a str,
            unlisted: bool,
            first: Option<&'a str>,
            looks: std::cell::Cell<usize>,
        }
        impl Source for Moving<'_> {
            fn list(&self, dir: &str) -> Result<Vec<(String, Kind)>> {
                let mut all = Folder(self.root).list(dir)?;
                all.retain(|(n, _)| !self.unlisted || join(dir, n) != self.at);
                Ok(all)
            }
            fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
                if path == self.at {
                    self.looks.set(self.looks.get() + 1);
                    if self.looks.get() == 1 && !self.unlisted {
                        return Ok(self.first.map(|t| t.as_bytes().to_vec()));
                    }
                }
                Folder(self.root).read(path)
            }
            fn is_dir(&self, dir: &str) -> Result<bool> {
                Folder(self.root).is_dir(dir)
            }
        }
        let dir = sample();
        let root = dir.path();
        fs::write(root.join("parts/p/parameters.json"), "{}").unwrap();
        fs::write(root.join(PARAMETERS), "{}").unwrap();
        let conflict = r#"{"conflicts": {"/params/x": {"ours": 1, "theirs": 2}}}"#;
        let state = |src: &dyn Source| {
            let project = Project::load_from(root, src).unwrap();
            let p = &project.parts[&id("p")];
            let errors = [
                p.file.as_ref().err(),
                p.parameters.as_ref().and_then(|r| r.as_ref().err()),
                p.features.values().find_map(|f| f.as_ref().err()),
                project.parameters.as_ref().and_then(|r| r.as_ref().err()),
            ];
            let errors = errors.map(|e| e.map(|e| e.message.clone()));
            (p.revision.clone(), errors)
        };
        for at in [
            "parts/p/features/a.json",
            "parts/p/part.json",
            "parts/p/parameters.json",
        ] {
            let good = fs::read(root.join(at)).unwrap();
            fs::write(root.join(at), conflict).unwrap();
            let now = state(&Folder(root));
            assert!(
                now.1.iter().flatten().any(|e| e.contains("conflict")),
                "{at}"
            );
            for (unlisted, first) in [(true, None), (false, None), (false, Some("{"))] {
                let src = Moving {
                    root,
                    at,
                    unlisted,
                    first,
                    looks: Default::default(),
                };
                let moving = state(&src);
                assert!(src.looks.get() <= 1, "{at}: read {} times", src.looks.get());
                assert_eq!(
                    moving.0 == now.0,
                    moving.1 == now.1,
                    "{at}: {moving:?} {now:?}"
                );
            }
            fs::write(root.join(at), good).unwrap();
        }
        // The project's own parameters are looked at once too.
        fs::write(root.join(PARAMETERS), conflict).unwrap();
        let src = Moving {
            root,
            at: PARAMETERS,
            unlisted: false,
            first: Some("{"),
            looks: Default::default(),
        };
        state(&src);
        assert_eq!(src.looks.get(), 1);
    }

    /// Lists an import feature `i` of `imports/bracket.step` as written
    /// against `bytes` in part `p`, after `a` and `b`.
    fn with_import(root: &Path, bytes: &[u8]) {
        let p = id("p");
        write_json(
            &part_path(root, &p),
            &PartFile::new(vec![id("a"), id("b"), id("i")]).to_json(),
        )
        .unwrap();
        let v = serde_json::json!({
            "body": 0,
            "file": {"blake3": ImportFile::new(bytes.to_vec()).blake3, "path": "imports/bracket.step"},
            "format": 5,
            "kind": "ryucad.feature",
            "type": "import",
        });
        write_json(&feature_path(root, &p, &id("i")), &v).unwrap();
    }

    #[test]
    fn imported_files_load_and_define_the_parts_that_read_them() {
        let dir = sample();
        let root = dir.path();
        let rev = || {
            Project::load(root).unwrap().parts[&id("p")]
                .revision
                .clone()
        };
        let r0 = rev();
        // A file nothing reads defines no part.
        fs::create_dir_all(root.join(IMPORTS)).unwrap();
        fs::write(root.join("imports/other.step"), "x").unwrap();
        assert_eq!(rev(), r0);
        with_import(root, b"ISO-10303-21;");
        let r1 = rev();
        assert_ne!(r1, r0);
        // The file arrives, then changes by hand: the feature's bytes
        // stay, the part's revision moves each time.
        fs::write(root.join("imports/bracket.step"), "ISO-10303-21;").unwrap();
        let r2 = rev();
        assert_ne!(r2, r1);
        fs::write(root.join("imports/bracket.step"), "ISO-10303-21; ").unwrap();
        let r3 = rev();
        assert_ne!(r3, r2);
        let project = Project::load(root).unwrap();
        let f = &project.imports["imports/bracket.step"];
        assert_eq!(&*f.bytes, b"ISO-10303-21; ");
        assert_eq!(
            f.blake3,
            blake3::hash(b"ISO-10303-21; ").to_hex().to_string()
        );
        assert_eq!(project.imports.len(), 2);
        // What isn't imports/<id>.step is unknown.
        fs::write(root.join("imports/Upper.step"), "x").unwrap();
        fs::write(root.join("imports/a.stp"), "x").unwrap();
        fs::create_dir_all(root.join("imports/sub")).unwrap();
        let project = Project::load(root).unwrap();
        assert_eq!(
            project.unknown,
            ["imports/Upper.step", "imports/a.stp", "imports/sub"]
        );
        assert_eq!(project.imports.len(), 2);
        assert_eq!(rev(), r3);
        // A PCBA document (ryueda 9.B) is an import too; near misses aren't.
        fs::write(root.join("imports/b.pcba.json"), "{}").unwrap();
        fs::write(root.join("imports/b.json"), "{}").unwrap();
        fs::write(root.join("imports/b.pcba.step"), "x").unwrap();
        let project = Project::load(root).unwrap();
        assert!(project.imports.contains_key("imports/b.pcba.json"));
        assert!(project.unknown.contains(&"imports/b.json".to_owned()));
        assert_eq!(
            project.imports.len(),
            3,
            "b.pcba.step is no STEP id: {:?}",
            project.imports.keys()
        );
    }

    #[test]
    fn reloading_an_imported_file_reloads_the_parts_that_read_it() {
        let dir = sample();
        let root = dir.path();
        with_import(root, b"one");
        fs::create_dir_all(root.join(IMPORTS)).unwrap();
        fs::write(root.join("imports/bracket.step"), "one").unwrap();
        let mut project = Project::load(root).unwrap();
        let same = |project: &Project| {
            assert_eq!(
                format!("{project:?}"),
                format!("{:?}", Project::load(root).unwrap())
            );
        };
        for (path, bytes) in [
            ("imports/bracket.step", Some("two")),
            ("imports/other.step", Some("x")),
            ("imports/bracket.step", None),
            ("imports/Bad.step", Some("x")),
            ("imports/Bad.step", None),
        ] {
            match bytes {
                Some(b) => fs::write(root.join(path), b).unwrap(),
                None => fs::remove_file(root.join(path)).unwrap(),
            }
            project.reload(&[path.into()]).unwrap();
            same(&project);
        }
    }

    /// Lists a sketch `s` holding one text in `fonts/label.ttf`, recorded
    /// against `bytes`, in part `p`, after `a` and `b`.
    fn with_font_text(root: &Path, bytes: &[u8]) {
        let p = id("p");
        write_json(
            &part_path(root, &p),
            &PartFile::new(vec![id("a"), id("b"), id("s")]).to_json(),
        )
        .unwrap();
        let v = serde_json::json!({
            "constraints": {},
            "entities": {
                "p1": {"m": [0, 0], "type": "point"},
                "t1": {"at": "p1", "font": {"blake3": ImportFile::new(bytes.to_vec()).blake3,
                    "file": "fonts/label.ttf"}, "height": "5 mm", "text": "AB", "type": "text"}
            },
            "format": super::super::sketch::TEXT_FORMAT,
            "kind": "ryucad.feature",
            "plane": "xy",
            "type": "sketch",
        });
        write_json(&feature_path(root, &p, &id("s")), &v).unwrap();
    }

    #[test]
    fn font_files_load_and_define_the_parts_whose_texts_read_them() {
        let dir = sample();
        let root = dir.path();
        let rev = || {
            Project::load(root).unwrap().parts[&id("p")]
                .revision
                .clone()
        };
        let r0 = rev();
        // A font nothing reads defines no part.
        fs::create_dir_all(root.join(FONTS)).unwrap();
        fs::write(root.join("fonts/other.otf"), "x").unwrap();
        assert_eq!(rev(), r0);
        with_font_text(root, b"one");
        let r1 = rev();
        assert_ne!(r1, r0);
        fs::write(root.join("fonts/label.ttf"), "one").unwrap();
        let r2 = rev();
        assert_ne!(r2, r1, "the file arriving moves the revision");
        fs::write(root.join("fonts/label.ttf"), "two").unwrap();
        let r3 = rev();
        assert_ne!(r3, r2, "the file changed by hand moves it again");
        let project = Project::load(root).unwrap();
        assert_eq!(&*project.fonts["fonts/label.ttf"].bytes, b"two");
        assert_eq!(project.fonts.len(), 2);
        assert_eq!(
            project.parts[&id("p")].fonts.keys().collect::<Vec<_>>(),
            ["fonts/label.ttf"]
        );
        // What isn't fonts/<name>.ttf or .otf is unknown.
        fs::write(root.join("fonts/a.woff2"), "x").unwrap();
        fs::write(root.join("fonts/b.TTF"), "x").unwrap();
        fs::create_dir_all(root.join("fonts/sub")).unwrap();
        let project = Project::load(root).unwrap();
        assert_eq!(
            project.unknown,
            ["fonts/a.woff2", "fonts/b.TTF", "fonts/sub"]
        );
        assert_eq!(project.fonts.len(), 2);
        assert_eq!(rev(), r3);
    }

    /// #1972's review: a font or import that links to a device is never
    /// read (it would never end); it is unknown, as any non-file there.
    #[cfg(unix)]
    #[test]
    fn links_to_devices_are_unknown_and_never_read() {
        let dir = sample();
        let root = dir.path();
        for at in ["fonts/zero.ttf", "imports/zero.step"] {
            fs::create_dir_all(root.join(at).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink("/dev/zero", root.join(at)).unwrap();
        }
        let project = Project::load(root).unwrap();
        assert_eq!(project.unknown, ["imports/zero.step", "fonts/zero.ttf"]);
        assert!(project.fonts.is_empty() && project.imports.is_empty());
    }

    #[test]
    fn reloading_a_font_file_reloads_the_parts_that_read_it() {
        let dir = sample();
        let root = dir.path();
        with_font_text(root, b"one");
        fs::create_dir_all(root.join(FONTS)).unwrap();
        fs::write(root.join("fonts/label.ttf"), "one").unwrap();
        let mut project = Project::load(root).unwrap();
        for (path, bytes) in [
            ("fonts/label.ttf", Some("two")),
            ("fonts/other.otf", Some("x")),
            ("fonts/label.ttf", None),
            ("fonts/Bad.woff", Some("x")),
            ("fonts/Bad.woff", None),
        ] {
            match bytes {
                Some(b) => fs::write(root.join(path), b).unwrap(),
                None => fs::remove_file(root.join(path)).unwrap(),
            }
            project.reload(&[path.into()]).unwrap();
            assert_eq!(
                format!("{project:?}"),
                format!("{:?}", Project::load(root).unwrap()),
                "after {path}"
            );
        }
    }

    #[test]
    fn fonts_are_project_files_a_revision_holds() {
        assert!(FOLDERS.contains(&FONTS));
        assert!(project_file("fonts/label.ttf"));
        assert!(!project_file("fonts/sub/label.ttf"));
        assert!(is_font_path("fonts/a.otf"));
        for p in [
            "fonts/.ttf",
            "fonts/..\\..\\x.ttf",
            "fonts/C:x.ttf",
            "fonts/a:b.otf",
            "fonts/a\u{0}.ttf",
            "fonts/a?.ttf",
            "fonts/a.TTF",
            "fonts/a.woff2",
            "fonts/sub/a.ttf",
            "imports/a.ttf",
        ] {
            assert!(!is_font_path(p), "{p}");
        }
    }

    #[test]
    fn a_part_hashes_only_the_hole_standards_its_holes_read() {
        use super::super::fixtures::house_standards as house;
        use super::super::hole_standards::HOLE_STANDARDS;
        let dir = sample();
        let root = dir.path();
        let p = id("p");
        write_json(
            &part_path(root, &p),
            &PartFile::new(vec![id("a"), id("b"), id("h")]).to_json(),
        )
        .unwrap();
        // A hole's file reads without its sketch or target being there.
        let write_hole = |fields: serde_json::Value| {
            let mut v = serde_json::json!({"format": 23, "kind": "ryucad.feature",
                "type": "hole", "sketch": "s", "form": "simple", "depth": "through_all",
                "targets": ["b"]});
            for (k, x) in fields.as_object().unwrap() {
                v[k] = x.clone();
            }
            write_json(&feature_path(root, &p, &id("h")), &v).unwrap();
        };
        let write_table = |t: &serde_json::Value| {
            write_json(&root.join(HOLE_STANDARDS), t).unwrap();
        };
        write_hole(serde_json::json!({"fastener": {"standard": "house_cap", "size": "M5"}}));
        let rev = || {
            let project = Project::load(root).unwrap();
            assert!(project.parts[&p].features[&id("h")].is_ok());
            project.parts[&p].revision.clone()
        };
        let none = rev();
        // A table without house_cap/M5: the part reads "missing" either way.
        let mut t = house();
        t["fasteners"].as_object_mut().unwrap().remove("house_cap");
        write_table(&t);
        assert_eq!(rev(), none, "an entry it doesn't read moves nothing");
        write_table(&house());
        let with = rev();
        assert_ne!(with, none);
        // Another fastener's change moves nothing; its own does.
        let mut t = house();
        t["fasteners"]["house_flat"]["M5"]["clearance"]["normal"] = serde_json::json!("5.7 mm");
        write_table(&t);
        assert_eq!(rev(), with);
        t["fasteners"]["house_cap"]["M5"]["clearance"]["normal"] = serde_json::json!("5.7 mm");
        write_table(&t);
        assert_ne!(rev(), with);
        // A note is no size: adding one, at any level, moves nothing.
        let edited = rev();
        t["format"] = serde_json::json!(2);
        t["note"] = serde_json::json!("house standard HS-12");
        t["fasteners"]["house_cap"]["M5"]["note"] = serde_json::json!("HS-12 table 4");
        t["fasteners"]["house_cap"]["M5"]["clearance"]["normal"] =
            serde_json::json!({"value": "5.7 mm", "note": "ISO 273 medium"});
        write_table(&t);
        assert_eq!(rev(), edited, "notes are unhashed");
        // A part whose holes read nothing hashes as before the table existed.
        write_hole(serde_json::json!({"diameter": "5 mm"}));
        let plain = rev();
        std::fs::remove_file(root.join(HOLE_STANDARDS)).unwrap();
        assert_eq!(rev(), plain);
    }

    #[test]
    fn the_hole_standards_are_read_with_the_project() {
        use super::super::fixtures::house_standards as house;
        use super::super::hole_standards::HOLE_STANDARDS;
        let dir = sample();
        let root = dir.path();
        let mut p = Project::load(root).unwrap();
        assert!(p.hole_standards.is_none());
        fs::write(
            root.join(HOLE_STANDARDS),
            super::super::canonical::to_string(&house()),
        )
        .unwrap();
        p.reload(&[HOLE_STANDARDS.to_owned()]).unwrap();
        let t = p.hole_standards.as_deref().unwrap().as_ref().unwrap();
        assert!(t.fastener("house_cap", "M5").is_some());
        assert!(!p.parts.is_empty());
        for part in p.parts.values() {
            assert!(part.hole_standards.is_some());
        }
        // A table that doesn't read fails no load: only what reads it.
        fs::write(root.join(HOLE_STANDARDS), "{").unwrap();
        p.reload(&[HOLE_STANDARDS.to_owned()]).unwrap();
        assert!(p.hole_standards.as_deref().unwrap().is_err());
        assert!(ROOT_FILES.contains(&"hole_standards.json"));
    }

    #[test]
    fn ryupdm_files_are_known_and_reload_nothing_they_dont_define() {
        let dir = sample();
        let root = dir.path();
        fs::write(properties_path(root, &id("p")), "{ not even json").unwrap();
        let mut project = Project::load(root).unwrap();
        assert!(project.unknown.is_empty());
        let rev = project.parts[&id("p")].revision.clone();
        fs::write(root.join(PDM_CONFIG), "{}").unwrap();
        project.reload(&[PDM_CONFIG.into()]).unwrap();
        assert_eq!(project.parts[&id("p")].revision, rev);
        fs::write(root.join(super::super::materials::MATERIALS), "{}").unwrap();
        project
            .reload(&[super::super::materials::MATERIALS.into()])
            .unwrap();
        assert_eq!(project.parts[&id("p")].revision, rev);
        assert!(project.unknown.is_empty());
        fs::write(properties_path(root, &id("p")), "{}").unwrap();
        project.reload(&["parts/p/properties.json".into()]).unwrap();
        assert_ne!(project.parts[&id("p")].revision, rev);
    }

    #[test]
    fn named_views_load_with_their_part_and_count_in_its_revision() {
        use super::super::views::{ViewFile, ViewProjection};
        let dir = sample();
        let root = dir.path();
        let p = id("p");
        let before = Project::load(root).unwrap();
        let rev = before.parts[&p].revision.clone();
        assert!(before.parts[&p].views.is_empty());
        let views = part_dir(root, &p).join("views");
        fs::create_dir_all(&views).unwrap();
        let view = ViewFile {
            eye_m: [0.1, -0.1, 0.1],
            target_m: [0.0; 3],
            up: [0.0, 0.0, 1.0],
            projection: ViewProjection::Orthographic { height_m: 0.05 },
            sections: Vec::new(),
            explode: None,
        };
        write_json(&views.join("detail.json"), &view.to_json()).unwrap();
        let mut project = Project::load(root).unwrap();
        let part = &project.parts[&p];
        assert_eq!(part.views[&id("detail")].as_ref().unwrap(), &view);
        assert_ne!(part.revision, rev);
        assert!(project.unknown.is_empty(), "{:?}", project.unknown);
        let with_one = part.revision.clone();
        // A view that doesn't read, or takes a standard name, fails in its
        // place; anything else there is unknown.
        fs::write(
            views.join("front.json"),
            canonical::to_string(&view.to_json()),
        )
        .unwrap();
        fs::write(views.join("broken.json"), "{").unwrap();
        fs::write(views.join("notes.txt"), "").unwrap();
        project
            .reload(&[
                "parts/p/views/front.json".into(),
                "parts/p/views/broken.json".into(),
                "parts/p/views/notes.txt".into(),
            ])
            .unwrap();
        let part = &project.parts[&p];
        assert_eq!(
            part.views[&id("front")].as_ref().unwrap_err().code,
            Code::InvalidId
        );
        let broken = part.views[&id("broken")].as_ref().unwrap_err();
        assert_eq!(
            (broken.code, broken.details["path"].as_str()),
            (Code::InvalidJson, Some("parts/p/views/broken.json"))
        );
        assert_eq!(project.unknown, ["parts/p/views/notes.txt"]);
        assert_ne!(part.revision, with_one);
        // Nothing else of the part changes.
        assert_eq!(part.order(), before.parts[&p].order());
    }

    #[test]
    fn manufacture_loads_with_its_part_and_counts_in_its_revision() {
        use super::super::manufacture::ManufactureFile;
        let dir = sample();
        let root = dir.path();
        let p = id("p");
        let before = Project::load(root).unwrap();
        let rev = before.parts[&p].revision.clone();
        assert!(before.parts[&p].manufacture.is_none());
        let at = part_dir(root, &p).join("manufacture.json");
        let mut file = ManufactureFile::default();
        file.set("process", Some("cnc".into())).unwrap();
        write_json(&at, &file.to_json()).unwrap();
        let after = Project::load(root).unwrap();
        let part = &after.parts[&p];
        assert_eq!(part.manufacture.as_ref().unwrap().as_ref().unwrap(), &file);
        assert_ne!(part.revision, rev);
        assert!(after.unknown.is_empty(), "{:?}", after.unknown);
        // A file that doesn't read is the part's fault, never the project's.
        std::fs::write(
            &at,
            "{\"format\": 1, \"kind\": \"ryucad.manufacture\", \"process\": \"laser\"}\n",
        )
        .unwrap();
        let bad = Project::load(root).unwrap();
        let e = bad.parts[&p]
            .manufacture
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap_err();
        assert_eq!(e.details["path"], "parts/p/manufacture.json");
    }

    #[test]
    fn appearance_loads_with_its_part_and_counts_in_its_revision() {
        use super::super::appearance::{AppearanceFile, Look};
        let dir = sample();
        let root = dir.path();
        let p = id("p");
        let before = Project::load(root).unwrap();
        let rev = before.parts[&p].revision.clone();
        assert!(before.parts[&p].appearance.is_none());
        let file = AppearanceFile {
            part: Some(Look {
                colour: Some("#d03030".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let at = part_dir(root, &p).join("appearance.json");
        write_json(&at, &file.to_json()).unwrap();
        let mut project = Project::load(root).unwrap();
        let part = &project.parts[&p];
        assert_eq!(part.appearance.as_ref().unwrap().as_ref().unwrap(), &file);
        assert_ne!(part.revision, rev);
        assert!(project.unknown.is_empty(), "{:?}", project.unknown);
        // A part's file colouring occurrences fails in its place; nothing
        // else of the part changes.
        let occurrences = AppearanceFile {
            occurrences: [(
                "a".to_owned(),
                Look {
                    opacity: Some(0.5),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        write_json(&at, &occurrences.to_json()).unwrap();
        project.reload(&["parts/p/appearance.json".into()]).unwrap();
        let part = &project.parts[&p];
        let e = part.appearance.as_ref().unwrap().as_ref().unwrap_err();
        assert_eq!(
            (
                e.code,
                e.details["path"].as_str(),
                e.details["pointer"].as_str()
            ),
            (
                Code::InvalidDocument,
                Some("parts/p/appearance.json"),
                Some("/occurrences")
            )
        );
        assert_eq!(part.order(), before.parts[&p].order());
        // Gone again, the part hashes as it did.
        fs::remove_file(&at).unwrap();
        project.reload(&["parts/p/appearance.json".into()]).unwrap();
        assert!(project.parts[&p].appearance.is_none());
        assert_eq!(project.parts[&p].revision, rev);
    }

    #[test]
    fn the_lock_defines_the_assemblies_placing_other_projects_parts() {
        use crate::doc::lock::{CadLock, LOCK, Lock};
        let dir = sample();
        let root = dir.path();
        let lib = crate::doc::id::ProjectId::from_bytes([7; 16]);
        let asm = |name: &str, project: Option<&str>| {
            let mut list = PartFile::new(vec![id("i")]);
            list.kind = crate::doc::files::PartKind::Assembly;
            write_json(&part_path(root, &id(name)), &list.to_json()).unwrap();
            let mut v = serde_json::json!({"format": 4, "kind": "ryucad.feature",
                "type": "instance", "part": "p", "rev": {"label": "A"},
                "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
            if let Some(p) = project {
                v["project"] = serde_json::json!(p);
                v["format"] = serde_json::json!(6);
            }
            write_json(&feature_path(root, &id(name), &id("i")), &v).unwrap();
        };
        asm("mine", None);
        asm("theirs", Some(lib.as_str()));
        let before = Project::load(root).unwrap();
        assert!(before.lock.is_none());
        // Every part but the one placing another project's part hashes as
        // before the lock existed.
        fs::write(
            root.join(LOCK),
            canonical::to_string(&Lock::default().to_json()),
        )
        .unwrap();
        let after = Project::load(root).unwrap();
        assert_eq!(after.lock, Some(Ok(Lock::default())));
        for (p, moved) in [("p", false), ("mine", false), ("theirs", true)] {
            let (a, b) = (
                &before.parts[&id(p)].revision,
                &after.parts[&id(p)].revision,
            );
            assert_eq!(a != b, moved, "{p}");
        }
        // A lock that doesn't read fails as itself, and every part still
        // loads.
        fs::write(root.join(LOCK), "{}").unwrap();
        let broken = Project::load(root).unwrap();
        let e = broken.lock.as_ref().unwrap().as_ref().unwrap_err();
        assert_eq!(
            (e.code, &e.details["path"]),
            (Code::LockInvalid, &serde_json::json!(LOCK))
        );
        assert!(broken.parts[&id("theirs")].file.is_ok());
        // Reloading after the lock changes is a fresh load.
        let mut project = after.clone();
        project.reload(&[LOCK.to_owned()]).unwrap();
        assert_eq!(
            project.parts[&id("theirs")].revision,
            broken.parts[&id("theirs")].revision
        );
    }

    #[test]
    fn drawings_and_the_templates_they_name_count_in_their_parts_revision() {
        let dir = sample();
        let root = dir.path();
        let p = id("p");
        let before = Project::load(root).unwrap();
        let rev = before.parts[&p].revision.clone();
        assert!(before.parts[&p].drawings.is_empty() && before.templates.is_empty());
        let drawings = part_dir(root, &p).join("drawings");
        fs::create_dir_all(&drawings).unwrap();
        let drawing = |template: &str| {
            serde_json::json!({"format": 1, "kind": "ryucad.drawing", "name": "P",
                "sheets": {"s1": {"name": "Sheet 1", "size": "iso_a4", "template": template}},
                "views": {}})
        };
        write_json(&drawings.join("d1.json"), &drawing("iso-a4")).unwrap();
        let project = Project::load(root).unwrap();
        let with_builtin = project.parts[&p].revision.clone();
        assert!(project.parts[&p].drawings[&id("d1")].is_ok());
        assert_ne!(with_builtin, rev);
        assert!(project.unknown.is_empty(), "{:?}", project.unknown);
        // A project template the drawing names counts by its bytes; one it
        // doesn't, not at all.
        write_json(&drawings.join("d1.json"), &drawing("ours")).unwrap();
        let missing = Project::load(root).unwrap().parts[&p].revision.clone();
        let templates = root.join("templates");
        fs::create_dir_all(&templates).unwrap();
        let t = serde_json::json!({"format": 1, "kind": "ryucad.drawing_template",
            "size": "iso_a4", "area": [[10, 10], [287, 200]]});
        write_json(&templates.join("ours.json"), &t).unwrap();
        write_json(&templates.join("other.json"), &t).unwrap();
        fs::write(templates.join("notes.txt"), "").unwrap();
        let project = Project::load(root).unwrap();
        let found = project.parts[&p].revision.clone();
        assert_ne!(found, missing);
        assert!(project.templates["ours"].template.is_ok());
        assert_eq!(project.unknown, ["templates/notes.txt"]);
        fs::remove_file(templates.join("other.json")).unwrap();
        assert_eq!(Project::load(root).unwrap().parts[&p].revision, found);
        // One that doesn't read fails in its place.
        fs::write(drawings.join("broken.json"), "{").unwrap();
        let project = Project::load(root).unwrap();
        let e = project.parts[&p].drawings[&id("broken")]
            .as_ref()
            .unwrap_err();
        assert_eq!(
            (e.code, e.details["path"].as_str()),
            (Code::InvalidJson, Some("parts/p/drawings/broken.json"))
        );
        // Gone again, the part hashes as it did.
        fs::remove_dir_all(&drawings).unwrap();
        assert_eq!(Project::load(root).unwrap().parts[&p].revision, rev);
    }

    #[test]
    fn motions_load_with_their_assembly_and_count_in_its_revision() {
        use super::super::files::PartKind;
        let dir = sample();
        let root = dir.path();
        let a = id("asm");
        let mut file = PartFile::new(Vec::new());
        file.kind = PartKind::Assembly;
        write_json(&part_path(root, &a), &file.to_json()).unwrap();
        write_json(
            &parameters_path(root, &a),
            &serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                                "parameters": {"swing": "6 deg"}}),
        )
        .unwrap();
        let before = Project::load(root).unwrap();
        let rev = before.parts[&a].revision.clone();
        assert!(before.parts[&a].motions.is_empty());
        let motions = part_dir(root, &a).join("motions");
        fs::create_dir_all(&motions).unwrap();
        let twist = serde_json::json!({"format": 1, "kind": "ryucad.motion", "steps": 13,
            "drives": [{"mate": "hinge", "angle": {"from": "-swing", "to": "swing"}}]});
        write_json(&motions.join("twist.json"), &twist).unwrap();
        let mut project = Project::load(root).unwrap();
        let part = &project.parts[&a];
        let m = part.motions[&id("twist")].as_ref().unwrap();
        // Read against the assembly's parameters.
        let super::super::motion::Drive::Mate { range, .. } = &m.drives[0] else {
            panic!()
        };
        assert!((range.to.radians() - 6f64.to_radians()).abs() < 1e-15);
        assert_eq!(
            part.motion_uses[&id("twist")].iter().collect::<Vec<_>>(),
            ["swing"]
        );
        assert_ne!(part.revision, rev);
        assert!(project.unknown.is_empty(), "{:?}", project.unknown);
        fs::write(motions.join("broken.json"), "{").unwrap();
        fs::write(motions.join("notes.txt"), "").unwrap();
        project
            .reload(&[
                "parts/asm/motions/broken.json".into(),
                "parts/asm/motions/notes.txt".into(),
            ])
            .unwrap();
        let broken = project.parts[&a].motions[&id("broken")]
            .as_ref()
            .unwrap_err();
        assert_eq!(broken.code, Code::InvalidJson);
        assert_eq!(project.unknown, ["parts/asm/motions/notes.txt"]);
        // In a part, a motion is the wrong kind of file.
        let motions_p = part_dir(root, &id("p")).join("motions");
        fs::create_dir_all(&motions_p).unwrap();
        write_json(&motions_p.join("twist.json"), &twist).unwrap();
        let project = Project::load(root).unwrap();
        let e = project.parts[&id("p")].motions[&id("twist")]
            .as_ref()
            .unwrap_err();
        assert_eq!(
            (e.code, e.details["path"].as_str()),
            (Code::WrongPartKind, Some("parts/p/motions/twist.json"))
        );
        // Gone again, the assembly hashes as it did.
        fs::remove_dir_all(&motions).unwrap();
        let project = Project::load(root).unwrap();
        assert_eq!(project.parts[&a].revision, rev);
    }

    #[test]
    fn explodes_load_with_their_assembly_and_count_in_its_revision() {
        use super::super::files::PartKind;
        let dir = sample();
        let root = dir.path();
        let a = id("asm");
        let mut file = PartFile::new(Vec::new());
        file.kind = PartKind::Assembly;
        write_json(&part_path(root, &a), &file.to_json()).unwrap();
        write_json(
            &parameters_path(root, &a),
            &serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                                "parameters": {"gap": "5 mm"}}),
        )
        .unwrap();
        let before = Project::load(root).unwrap();
        let rev = before.parts[&a].revision.clone();
        assert!(before.parts[&a].explodes.is_empty());
        let explodes = part_dir(root, &a).join("explodes");
        fs::create_dir_all(&explodes).unwrap();
        let apart = serde_json::json!({"format": 1, "kind": "ryucad.explode", "steps": [
            {"instances": ["lid"], "translate": ["0 mm", "0 mm", "2 * gap"]}
        ]});
        write_json(&explodes.join("apart.json"), &apart).unwrap();
        let mut project = Project::load(root).unwrap();
        let part = &project.parts[&a];
        let e = part.explodes[&id("apart")].as_ref().unwrap();
        // Read against the assembly's parameters.
        assert_eq!(e.steps[0].translate.as_ref().unwrap()[2].meters(), 0.01);
        assert_ne!(part.revision, rev);
        assert!(project.unknown.is_empty(), "{:?}", project.unknown);
        // One that doesn't read fails in its place; anything else there is
        // unknown.
        fs::write(explodes.join("broken.json"), "{").unwrap();
        fs::write(explodes.join("notes.txt"), "").unwrap();
        project
            .reload(&[
                "parts/asm/explodes/broken.json".into(),
                "parts/asm/explodes/notes.txt".into(),
            ])
            .unwrap();
        let broken = project.parts[&a].explodes[&id("broken")]
            .as_ref()
            .unwrap_err();
        assert_eq!(broken.code, Code::InvalidJson);
        assert_eq!(project.unknown, ["parts/asm/explodes/notes.txt"]);
        // In a part, an explode is the wrong kind of file.
        let explodes_p = part_dir(root, &id("p")).join("explodes");
        fs::create_dir_all(&explodes_p).unwrap();
        write_json(&explodes_p.join("apart.json"), &apart).unwrap();
        let project = Project::load(root).unwrap();
        let e = project.parts[&id("p")].explodes[&id("apart")]
            .as_ref()
            .unwrap_err();
        assert_eq!(
            (e.code, e.details["path"].as_str()),
            (Code::WrongPartKind, Some("parts/p/explodes/apart.json"))
        );
        // Gone again, the assembly hashes as it did.
        fs::remove_dir_all(&explodes).unwrap();
        let project = Project::load(root).unwrap();
        assert_eq!(project.parts[&a].revision, rev);
    }

    #[test]
    fn parts_read_the_projects_parameters() {
        let dir = sample();
        let root = dir.path();
        let (p, q) = (id("p"), id("q"));
        // Part `q`, a copy of `p` that will read nothing of the project.
        fs::create_dir_all(part_dir(root, &q)).unwrap();
        fs::copy(part_path(root, &p), part_path(root, &q)).unwrap();
        fs::create_dir_all(part_dir(root, &q).join("features")).unwrap();
        for f in ["a", "b"] {
            fs::copy(
                feature_path(root, &p, &id(f)),
                feature_path(root, &q, &id(f)),
            )
            .unwrap();
        }
        let before = Project::load(root).unwrap();
        let rev = |pr: &Project, part: &Id| pr.parts[part].revision.clone();
        let params = |v: serde_json::Value| {
            write_json(
                &project_parameters_path(root),
                &serde_json::json!({"format": 1, "kind": "ryucad.parameters", "parameters": v}),
            )
            .unwrap();
        };
        params(serde_json::json!({"wall": "3 mm", "gap": "wall / 2", "unused": "1 mm"}));
        // Feature `a` of `p` reads `gap`, through its own parameter `r`.
        write_json(
            &parameters_path(root, &p),
            &serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                                "parameters": {"r": "gap * 2"}}),
        )
        .unwrap();
        let a = feature_path(root, &p, &id("a"));
        let text = fs::read_to_string(&a).unwrap();
        fs::write(&a, text.replace("\"1 mm\"", "\"r\"")).unwrap();
        let project = Project::load(root).unwrap();
        assert!(project.unknown.is_empty(), "{:?}", project.unknown);
        assert_eq!(project.env.get("gap").unwrap().x, 0.0015);
        let part = &project.parts[&p];
        assert_eq!(
            part.features[&id("a")]
                .as_ref()
                .unwrap()
                .primitive()
                .unwrap()
                .meters("radius"),
            0.003
        );
        // What it reads, closed over what that reads.
        assert_eq!(
            part.project_reads,
            BTreeSet::from(["gap".to_owned(), "wall".to_owned()])
        );
        assert!(project.parts[&q].project_reads.is_empty());
        // `q` reads nothing, so it hashes as before; `p` follows the text
        // of what it reads, and only that.
        assert_eq!(rev(&project, &q), rev(&before, &q));
        params(serde_json::json!({"wall": "3 mm", "gap": "wall / 2", "unused": "2 mm"}));
        let again = Project::load(root).unwrap();
        assert_eq!(rev(&again, &p), rev(&project, &p));
        params(serde_json::json!({"wall": "4 mm", "gap": "wall / 2", "unused": "2 mm"}));
        let moved = Project::load(root).unwrap();
        assert_ne!(rev(&moved, &p), rev(&project, &p));
        assert_eq!(rev(&moved, &q), rev(&before, &q));
        // A change to the root file reloads every part.
        let mut reloaded = project.clone();
        reloaded.reload(&[PARAMETERS.into()]).unwrap();
        assert_eq!(rev(&reloaded, &p), rev(&moved, &p));
        // A part parameter named as a project one fails, and what reads it.
        params(serde_json::json!({"wall": "3 mm", "gap": "wall / 2", "r": "1 mm"}));
        let shadowed = Project::load(root).unwrap();
        let e = shadowed.parts[&p].features[&id("a")].as_ref().unwrap_err();
        assert_eq!(e.code, Code::ParameterShadows);
        assert!(shadowed.parts[&q].features[&id("a")].is_ok());
        // The shadow moves `p`'s revision, though what it reads is as it
        // was, and its text moves it again; `q` shadows nothing.
        assert_ne!(rev(&shadowed, &p), rev(&project, &p));
        assert_eq!(rev(&shadowed, &q), rev(&before, &q));
        params(serde_json::json!({"wall": "3 mm", "gap": "wall / 2", "r": "2 mm"}));
        assert_ne!(rev(&Project::load(root).unwrap(), &p), rev(&shadowed, &p));
        // A root file that can't be read fails the features reading a name
        // their part lacks, naming the file; the rest build.
        fs::write(project_parameters_path(root), "{ nope").unwrap();
        let broken = Project::load(root).unwrap();
        assert_eq!(
            broken
                .parameters
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap_err()
                .code,
            Code::InvalidJson
        );
        let e = broken.parts[&p].features[&id("a")].as_ref().unwrap_err();
        assert_eq!(
            (e.code, e.details["parameters"].as_str()),
            (Code::InvalidJson, Some("parameters.json"))
        );
        assert!(broken.parts[&p].features[&id("b")].is_ok());
        assert_eq!(rev(&broken, &q), rev(&before, &q));
        fs::write(project_parameters_path(root), "{ nope!").unwrap();
        assert_ne!(rev(&Project::load(root).unwrap(), &p), rev(&broken, &p));
    }

    #[test]
    fn features_read_the_parts_parameters() {
        let dir = sample();
        let root = dir.path();
        let p = id("p");
        let before = Project::load(root).unwrap().parts[&p].revision.clone();
        write_json(
            &parameters_path(root, &p),
            &serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                                "parameters": {"r": "3 mm"}}),
        )
        .unwrap();
        let a = feature_path(root, &p, &id("a"));
        let text = fs::read_to_string(&a).unwrap();
        fs::write(&a, text.replace("\"1 mm\"", "\"r * 2\"")).unwrap();
        let project = Project::load(root).unwrap();
        let part = &project.parts[&p];
        assert!(project.unknown.is_empty());
        assert_ne!(part.revision, before);
        assert_eq!(part.env.get("r").unwrap().x, 0.003);
        let f = part.features[&id("a")].as_ref().unwrap();
        assert_eq!(f.primitive().unwrap().meters("radius"), 0.006);
        // The revision follows the parameters.
        write_json(
            &parameters_path(root, &p),
            &serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                                "parameters": {"r": "4 mm"}}),
        )
        .unwrap();
        let again = Project::load(root).unwrap();
        assert_ne!(again.parts[&p].revision, part.revision);
        assert_eq!(
            again.parts[&p].features[&id("a")]
                .as_ref()
                .unwrap()
                .primitive()
                .unwrap()
                .meters("radius"),
            0.008
        );
        // A broken parameters file fails the features that read it, alone.
        fs::write(parameters_path(root, &p), "{ nope").unwrap();
        let broken = Project::load(root).unwrap();
        let part = &broken.parts[&p];
        assert_eq!(
            part.parameters.as_ref().unwrap().as_ref().unwrap_err().code,
            Code::InvalidJson
        );
        let e = part.features[&id("a")].as_ref().unwrap_err();
        assert_eq!(
            (e.code, e.details["path"].as_str()),
            (Code::InvalidJson, Some("parts/p/features/a.json"))
        );
        assert_eq!(e.details["parameters"], "parts/p/parameters.json");
        assert!(part.features[&id("b")].is_ok());
    }

    #[test]
    fn atomic_writes_leave_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/c.json");
        write_atomic(&path, "one").unwrap();
        write_atomic(&path, "two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["c.json"]);
    }

    #[test]
    fn a_folder_with_parts_and_no_manifest_is_damaged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let part = root.join("parts/p");
        fs::create_dir_all(part.join("features")).unwrap();
        fs::write(
            part.join("part.json"),
            r#"{"features":[],"format":1,"kind":"ryucad.part"}"#,
        )
        .unwrap();
        let e = find_root(&part.join("features")).unwrap_err();
        assert_eq!(e.code, Code::ProjectDamaged);
        assert_eq!(find_project(&part).unwrap(), (plain(root.clone()), true));
        // Some other folder called parts isn't a project.
        fs::write(part.join("part.json"), "{}").unwrap();
        assert_ne!(find_root(&part).unwrap_err().code, Code::ProjectDamaged);
    }

    #[test]
    fn a_part_keeps_what_each_explode_names() {
        use crate::doc::source::Source;
        let text = |v: serde_json::Value| crate::doc::canonical::to_string(&v).into_bytes();
        let mut src: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        src.insert(
            "ryucad.json".into(),
            text(serde_json::json!({"default_unit": "mm", "format": 1, "kind": "ryucad.project"})),
        );
        src.insert(
            "parts/asm/part.json".into(),
            text(
                serde_json::json!({"features": [], "format": 3, "kind": "ryucad.part",
                                    "part_kind": "assembly"}),
            ),
        );
        src.insert(
            "parts/asm/parameters.json".into(),
            text(serde_json::json!({"format": 1, "kind": "ryucad.parameters",
                                    "parameters": {"lift": "5 mm"}})),
        );
        // One explode reads `lift`; one doesn't read as an explode at all,
        // yet what its text names is still known.
        src.insert(
            "parts/asm/explodes/apart.json".into(),
            text(serde_json::json!({"format": 1, "kind": "ryucad.explode",
                                    "steps": [{"instances": ["one"],
                                               "translate": ["0 mm", "0 mm", "lift"]}]})),
        );
        // A field no explode has: `ExplodeFile::from_json` refuses it
        // (`Obj::finish`), but its text still names `lift`.
        src.insert(
            "parts/asm/explodes/broken.json".into(),
            text(
                serde_json::json!({"format": 1, "kind": "ryucad.explode", "extra": true,
                                    "steps": [{"instances": ["one"],
                                               "translate": ["0 mm", "0 mm", "lift * 2"]}]}),
            ),
        );
        assert!(src.read("parts/asm/part.json").unwrap().is_some());
        let project = Project::load_from(Path::new("/explodes"), &src).unwrap();
        let asm = &project.parts[&Id::parse("asm", "part").unwrap()];
        let e = |s: &str| Id::parse(s, "explode").unwrap();
        assert_eq!(
            asm.explode_uses,
            BTreeMap::from([
                (e("apart"), BTreeSet::from(["lift".to_owned()])),
                (e("broken"), BTreeSet::from(["lift".to_owned()])),
            ])
        );
        assert!(asm.explodes[&e("broken")].is_err());
    }
}
