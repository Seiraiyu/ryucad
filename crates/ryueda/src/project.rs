//! A project: a folder with `ryueda.json`, its own library under
//! `library/`, and library projects beside it that its manifest names by
//! alias. A library project is a project whose manifest says
//! `project_kind: library`; it holds a library and no design.

use crate::design::{self, Connectivity};
use crate::doc;
use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::footprint::Footprint;
use crate::id::{Id, ProjectId};
use crate::libcomp::{LibComp, LibRef};
use crate::library::{self, Library, Loaded, ObjKind};
use crate::source::{Source, join, plain};
use crate::symbol::Symbol;
use crate::units::Unit;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const MANIFEST: &str = "ryueda.json";
pub const KIND: &str = "ryueda.project";
pub const FORMAT: u64 = 1;
/// A manifest with properties or schematic settings.
pub const FORMAT_2: u64 = 2;
/// A manifest naming the project it was forked from (`pdm new-id`;
/// design 629); 10.C's library pins and URLs are format 3 too.
pub const FORMAT_3: u64 = 3;
/// The alias of a project's own library, never written.
pub const SELF: &str = "self";
/// ERC's severities and waivers, beside the manifest.
pub const ERC: &str = "erc.json";
/// The schematic lint's preferences, beside the manifest.
pub const LINT: &str = "lint.json";
/// The project's style, beside the manifest (plan 2.E).
pub const STYLE: &str = crate::style::FILE;
/// The project's sourcing (design 347), beside the manifest.
pub const PARTS: &str = "parts.json";
/// The Git attributes file, beside the manifest.
pub const ATTRIBUTES: &str = ".gitattributes";
/// Which commit each pinned label of a library in another repository
/// resolved to (design 629): ryupdm's lock, this kind.
pub const LOCK: &str = "ryueda.lock";
pub const LOCK_KIND: &str = "ryueda.lock";
/// The files at a project's root that it is made of.
pub const ROOT_FILES: [&str; 8] = [
    MANIFEST,
    ATTRIBUTES,
    ERC,
    LINT,
    PARTS,
    STYLE,
    crate::pdm::PDM_CONFIG,
    LOCK,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    /// Designs and a library of its own.
    #[default]
    Design,
    /// Only a library, for other projects to name.
    Library,
}

impl ProjectKind {
    fn is_design(&self) -> bool {
        *self == ProjectKind::Design
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// 128 random bits, written at `init`: the same form as a ryucad
    /// manifest's, so ryupdm can name ryueda projects.
    pub project: ProjectId,
    /// The unit of lengths an agent types as bare numbers.
    pub default_unit: Unit,
    #[serde(default, skip_serializing_if = "ProjectKind::is_design")]
    pub project_kind: ProjectKind,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub libraries: BTreeMap<Id, Alias>,
    /// The outermost level of properties (format 2).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: crate::props::Properties,
    /// How schematics are drawn (format 2): the sheet's paper.
    #[serde(default, skip_serializing_if = "Schematic::is_default")]
    pub schematic: Schematic,
    /// The project this one was copied from, once `pdm new-id` gave it an
    /// ID of its own (format 3): its records naming that ID are the
    /// upstream's history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<ForkedFrom>,
}

/// The project a fork's ID replaced, and the commit it was at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForkedFrom {
    pub project: ProjectId,
    pub commit: String,
}

/// A project's schematic settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schematic {
    #[serde(default)]
    pub sheet: Sheet,
    /// The library project (an alias in `libraries`) whose `style.json`
    /// is the organisation's style (plan 2.E).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_from: Option<Id>,
}

impl Schematic {
    fn is_default(&self) -> bool {
        *self == Schematic::default()
    }
}

/// The paper a schematic's sheets are laid out to fit: `size` the
/// largest, and with `fit` each sheet on the smallest of `sizes` (up to
/// `size`) that holds it (plan 2.A).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    #[serde(default)]
    pub size: PaperSize,
    #[serde(default)]
    pub orientation: Orientation,
    /// Each sheet on the smallest paper of `sizes` that holds it; off,
    /// every sheet is `size`.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub fit: bool,
    /// The papers a sheet may take, up to `size`.
    #[serde(default = "default_sizes", skip_serializing_if = "is_default_sizes")]
    pub sizes: Vec<PaperSize>,
}

fn yes() -> bool {
    true
}

fn is_yes(v: &bool) -> bool {
    *v
}

fn default_sizes() -> Vec<PaperSize> {
    vec![PaperSize::A4, PaperSize::A3]
}

fn is_default_sizes(v: &[PaperSize]) -> bool {
    v == default_sizes().as_slice()
}

impl Default for Sheet {
    fn default() -> Sheet {
        Sheet {
            size: PaperSize::default(),
            orientation: Orientation::default(),
            fit: true,
            sizes: default_sizes(),
        }
    }
}

impl PaperSize {
    /// Every size, as files name them.
    pub const ALL: [PaperSize; 10] = [
        PaperSize::A4,
        PaperSize::A3,
        PaperSize::A2,
        PaperSize::A1,
        PaperSize::A0,
        PaperSize::AnsiA,
        PaperSize::AnsiB,
        PaperSize::AnsiC,
        PaperSize::AnsiD,
        PaperSize::AnsiE,
    ];

    /// Its long side, for ordering the series.
    fn long(self) -> i64 {
        let s = Sheet {
            size: self,
            ..Sheet::default()
        };
        s.size_nm().0
    }

    /// Its name in files (`a4`, `ansi_b`).
    pub fn as_str(self) -> &'static str {
        match self {
            PaperSize::A4 => "a4",
            PaperSize::A3 => "a3",
            PaperSize::A2 => "a2",
            PaperSize::A1 => "a1",
            PaperSize::A0 => "a0",
            PaperSize::AnsiA => "ansi_a",
            PaperSize::AnsiB => "ansi_b",
            PaperSize::AnsiC => "ansi_c",
            PaperSize::AnsiD => "ansi_d",
            PaperSize::AnsiE => "ansi_e",
        }
    }

    /// The size a file's name gives.
    pub fn parse(name: &str) -> Option<PaperSize> {
        PaperSize::ALL.into_iter().find(|p| p.as_str() == name)
    }
}

/// ISO A4 to A0 and ANSI A to E.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PaperSize {
    A4,
    #[default]
    A3,
    A2,
    A1,
    A0,
    AnsiA,
    AnsiB,
    AnsiC,
    AnsiD,
    AnsiE,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    #[default]
    Landscape,
    Portrait,
}

impl Sheet {
    /// The papers a sheet may take, smallest first, the project's size
    /// last; none when `fit` is off.
    pub fn series(&self) -> Vec<PaperSize> {
        if !self.fit {
            return Vec::new();
        }
        let top = self.size.long();
        let mut out: Vec<PaperSize> = self
            .sizes
            .iter()
            .copied()
            .filter(|s| s.long() <= top && *s != self.size)
            .collect();
        out.sort_by_key(|s| s.long());
        out.dedup();
        out.push(self.size);
        out
    }

    /// The paper's width and height in nanometres.
    pub fn size_nm(&self) -> (i64, i64) {
        const MM: i64 = 1_000_000;
        const IN: i64 = 25_400_000;
        let (long, short) = match self.size {
            PaperSize::A4 => (297 * MM, 210 * MM),
            PaperSize::A3 => (420 * MM, 297 * MM),
            PaperSize::A2 => (594 * MM, 420 * MM),
            PaperSize::A1 => (841 * MM, 594 * MM),
            PaperSize::A0 => (1189 * MM, 841 * MM),
            PaperSize::AnsiA => (11 * IN, 17 * IN / 2),
            PaperSize::AnsiB => (17 * IN, 11 * IN),
            PaperSize::AnsiC => (22 * IN, 17 * IN),
            PaperSize::AnsiD => (34 * IN, 22 * IN),
            PaperSize::AnsiE => (44 * IN, 34 * IN),
        };
        match self.orientation {
            Orientation::Landscape => (long, short),
            Orientation::Portrait => (short, long),
        }
    }
}

/// A library project: by its folder relative to this one, in this
/// repository; or, with `url`, in another repository at `path` inside it
/// (`""` for its root). `labels` pins components (design 629).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alias {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The library project's ID: written with `url`, and once one of its
    /// components is pinned (format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// Each pinned component's label (format 3).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<Id, String>,
}

impl Alias {
    /// A library project in this repository, nothing pinned.
    pub fn local(path: &str) -> Alias {
        Alias {
            path: path.to_owned(),
            url: None,
            project: None,
            labels: BTreeMap::new(),
        }
    }

    /// Whether it is in another repository.
    pub fn is_foreign(&self) -> bool {
        self.url.is_some()
    }

    /// Whether it needs format 3.
    fn is_format_3(&self) -> bool {
        self.url.is_some() || self.project.is_some() || !self.labels.is_empty()
    }
}

impl Manifest {
    pub fn new(project: ProjectId, default_unit: Unit, kind: ProjectKind) -> Manifest {
        Manifest {
            project,
            default_unit,
            project_kind: kind,
            libraries: BTreeMap::new(),
            properties: BTreeMap::new(),
            schematic: Schematic::default(),
            forked_from: None,
        }
    }

    /// Reads a manifest. An alias named `self` is refused: it would stand
    /// in for the project's own library, so writes would land in another
    /// project, outside the activity log.
    pub fn read(bytes: &[u8]) -> Result<Manifest> {
        let m: Manifest = doc::read(bytes, MANIFEST, KIND, FORMAT_3)?;
        for url in m.libraries.values().filter_map(|a| a.url.as_deref()) {
            ryu_doc::address::note(url);
        }
        if let Some(f) = crate::props::faults(&m.properties, "/properties").first() {
            return Err(f.error.clone().with("path", MANIFEST));
        }
        if m.libraries.keys().any(|a| a.as_str() == SELF) {
            return Err(Error::new(
                Code::InvalidDocument,
                format!("{MANIFEST}: no library may be named {SELF}, the project's own"),
            )
            .with("path", MANIFEST)
            .with("pointer", format!("/libraries/{SELF}")));
        }
        for (alias, a) in &m.libraries {
            let at = format!("/libraries/{alias}");
            if a.url.is_some() && a.project.is_none() {
                return Err(Error::new(
                    Code::InvalidDocument,
                    format!(
                        "{MANIFEST}: library {alias} is in another repository and names no project"
                    ),
                )
                .with("path", MANIFEST)
                .with("pointer", format!("{at}/project")));
            }
            if a.url.as_deref().is_some_and(|u| u.trim().is_empty()) {
                return Err(Error::new(
                    Code::InvalidDocument,
                    format!("{MANIFEST}: library {alias}'s url is empty"),
                )
                .with("path", MANIFEST)
                .with("pointer", format!("{at}/url")));
            }
            if a.url.is_some()
                && !a.path.is_empty()
                && (!path_ok(&a.path) || a.path.split('/').any(|s| s == ".."))
            {
                return Err(Error::new(
                    Code::InvalidDocument,
                    format!(
                        "{MANIFEST}: library {alias}'s path {:?} isn't folder names joined by /",
                        a.path
                    ),
                )
                .with("path", MANIFEST)
                .with("pointer", format!("{at}/path")));
            }
            if let Some((c, _)) = a.labels.iter().find(|(_, l)| l.trim().is_empty()) {
                return Err(Error::new(
                    Code::InvalidDocument,
                    format!("{MANIFEST}: {alias}/{c} is pinned to no label"),
                )
                .with("path", MANIFEST)
                .with("pointer", format!("{at}/labels/{c}")));
            }
        }
        Ok(m)
    }

    /// Its canonical text: format 2 only when it holds what format 1
    /// can't.
    pub fn to_text(&self) -> String {
        let format =
            if self.forked_from.is_some() || self.libraries.values().any(Alias::is_format_3) {
                FORMAT_3
            } else if !self.properties.is_empty() || self.schematic != Schematic::default() {
                FORMAT_2
            } else {
                FORMAT
            };
        doc::to_string(self, KIND, format)
    }
}

/// Whether `path` is written as an alias's path must be: relative, with
/// `/` between names, none of them empty or `.`, nothing a platform would
/// read as a root or drive (`/x`, `C:`, `\\`).
pub fn path_ok(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains(':')
        && path.split('/').all(|s| !s.is_empty() && s != ".")
}

/// Where each alias's library project is, relative to the project (as the
/// manifest writes it), or why it can't be used: a path written wrong, no
/// project there, not a library, one naming libraries of its own, or one
/// outside the repository (outside a repository, outside the project's
/// parent folder), through a symlink or not.
pub fn resolve(root: &Path, m: &Manifest) -> BTreeMap<Id, Result<String>> {
    let canonical = root.canonicalize().map(plain);
    let fence = canonical.as_ref().ok().and_then(|r| boundary(r));
    m.libraries
        .iter()
        .map(|(alias, a)| {
            let found = match &a.url {
                Some(url) => Err(Error::new(
                    Code::LibraryForeignWorking,
                    format!(
                        "library {alias} is in another repository ({url}): only its pinned components are read; pin them with `ryueda lib pin`"
                    ),
                )),
                None => resolve_one(
                    root,
                    &a.path,
                    a.project.as_ref(),
                    canonical.as_deref().ok(),
                    fence.as_deref(),
                ),
            };
            (
                alias.clone(),
                found.map_err(|e| e.with("alias", alias).with("path", &a.path)),
            )
        })
        .collect()
}

/// The folder library projects must be in: the repository holding `root`,
/// else `root`'s parent.
fn boundary(root: &Path) -> Option<PathBuf> {
    root.ancestors()
        .find(|d| d.join(".git").exists())
        .or(root.parent())
        .map(Path::to_path_buf)
}

fn missing(why: &str) -> Error {
    Error::new(Code::LibraryMissing, why.to_owned())
}

fn resolve_one(
    root: &Path,
    path: &str,
    expected: Option<&ProjectId>,
    canonical: Option<&Path>,
    fence: Option<&Path>,
) -> Result<String> {
    if !path_ok(path) {
        return Err(missing(&format!(
            "library path {path:?} isn't a relative path of folder names joined by /"
        )));
    }
    let at = path.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
    let found = at
        .canonicalize()
        .map(plain)
        .map_err(|_| missing(&format!("no folder at {path}")))?;
    let (Some(canonical), Some(fence)) = (canonical, fence) else {
        return Err(missing("the project's own folder can't be found"));
    };
    if found == canonical || !found.starts_with(fence) {
        return Err(missing(&format!(
            "{path} isn't a library project beside this one, inside {}",
            fence.display()
        )));
    }
    let bytes = std::fs::read(found.join(MANIFEST))
        .map_err(|_| missing(&format!("{path} holds no ryueda project ({MANIFEST})")))?;
    let m = Manifest::read(&bytes)
        .map_err(|e| missing(&format!("{path}/{MANIFEST}: {}", e.message)))?;
    if m.project_kind != ProjectKind::Library {
        return Err(missing(&format!(
            "{path} is a design project, not a library project"
        )));
    }
    if let Some(want) = expected
        && m.project != *want
    {
        return Err(Error::new(
            Code::DependencyProjectMismatch,
            format!(
                "{path} holds project {}, not {want}, which the manifest names",
                m.project
            ),
        )
        .with("project", want)
        .with("found", &m.project));
    }
    if !m.libraries.is_empty() {
        return Err(Error::new(
            Code::LibraryNested,
            format!("{path} names libraries of its own; a library project can't"),
        ));
    }
    Ok(path.to_owned())
}

/// Each pinned component, by (alias, component): [`Project::pinned`].
pub type PinnedMap = BTreeMap<(String, Id), Result<Arc<crate::pin::Pinned>>>;

/// A loaded project.
#[derive(Clone, Debug)]
pub struct Project {
    pub root: PathBuf,
    pub manifest: Manifest,
    /// A hash of the files that define the project as a whole: the
    /// manifest, `erc.json`, the designs, rails and classes. Writes to
    /// them are guarded by it.
    pub revision: String,
    /// [`Project::revision`] without the recorded reviews (ryueda 22.F):
    /// what a review's verdict was given at, so recording the verdict,
    /// or a finding, doesn't make it stale.
    pub reviewed: String,
    /// `self` and every alias, each its library or why it can't be used.
    /// Shared: a project carried by a board write
    /// ([`Project::with_writes`]) copies a pointer (ryueda 21.B).
    pub libraries: Arc<BTreeMap<String, Result<Library>>>,
    /// Each pinned component, by (alias, component), as its label has it
    /// or why it can't be read: a library of its own (design 629).
    pub pinned: Arc<PinnedMap>,
    /// Designs, blocks, rails and classes; shared as the libraries are.
    pub conn: Arc<Connectivity>,
    /// `erc.json`, read (empty when there is none) with its faults.
    pub erc: Loaded<crate::erc::Config>,
    /// `lint.json`, read (the defaults when there is none) with its faults.
    pub lint: Loaded<ryusch::lint::Prefs>,
    /// `lint.json`'s `board`: what every board of the project is linted
    /// under (ryueda 16.I); nothing when the file doesn't read.
    pub lint_board: crate::board::lint::Prefs,
    /// `parts.json`, read (the defaults when there is none) with its faults.
    pub parts: Loaded<crate::sourcing::Config>,
    /// `style.json`, read (the empty style when there is none) with its
    /// faults.
    pub style: Loaded<crate::style::Style>,
    /// The organisation's style, when the manifest names one.
    pub org_style: Option<OrgStyle>,
    /// Boards (design 732), by ID. Not in [`Project::revision`]: each
    /// board has its own.
    pub boards: BTreeMap<Id, crate::board::load::BoardFiles>,
    /// The faults of files under `boards/` that aren't a board's, and of
    /// boards naming a design the project doesn't have.
    pub board_faults: Vec<Fault>,
    /// A project's own fab presets (design 924), by ID; in the revision.
    pub presets: crate::board::preset::Presets,
    /// Design imports' records (design 1145), by name; in the revision.
    pub imports: BTreeMap<Id, Loaded<crate::import::record::Record>>,
    /// Testbenches (design 1144, 12.C), by ID, each with its own faults;
    /// in the revision when there are any.
    pub sims: BTreeMap<Id, Loaded<crate::sim::bench::Bench>>,
    /// The faults of files in `sims/` that aren't testbenches.
    pub sim_faults: Vec<Fault>,
    /// Design review's checklist files (ryueda 12.F), by ID; in the
    /// revision when there are any.
    pub checklists: BTreeMap<Id, Loaded<crate::dreview::checklist::Checklist>>,
    /// Recorded reviews (ryueda 12.F), by ID; in the revision when there
    /// are any.
    pub reviews: BTreeMap<Id, Loaded<crate::dreview::record::Review>>,
    /// The faults of files in `review/` that are neither.
    pub review_faults: Vec<Fault>,
    /// Comments, requests and assumptions (ryueda 19.A), by ID; never in
    /// the revision, so they never trip `--expect`.
    pub comments: BTreeMap<Id, Loaded<crate::comment::Comment>>,
    /// The faults of files in `comments/` that aren't comments.
    pub comment_faults: Vec<Fault>,
    /// The project's schematic rules (ryueda 18.D), `rules/<id>.json`,
    /// by ID, each with its own faults; `project:` in effect.
    pub rules: BTreeMap<Id, Loaded<crate::rulelang::rule::Rule>>,
    /// The faults of files in `rules/` that aren't rules.
    pub rule_faults: Vec<Fault>,
    /// [`Project::board_faults`] in its parts, so a board write re-judges
    /// only its board (ryueda 21.B).
    pub(crate) board_parts: BoardFaultParts,
    /// What is derived from the design, kept for this project value
    /// (ryueda 21.B, #1126): see [`Memo`].
    pub(crate) memo: Memo,
}

/// The design's flattened netlists, each computed once for a project
/// value ([`crate::netlist::flattened`]) and carried by
/// [`Project::with_writes`] while no design file is written (ryueda
/// 21.B, #1126). Computed outside the lock, never inside a `OnceLock`
/// (the 7.G deadlock). A clone of a project starts empty: a clone can be
/// changed, and nothing it derived before may survive that.
#[derive(Default)]
pub struct Memo(Arc<Mutex<MemoMaps>>);

#[derive(Default)]
struct MemoMaps {
    nets: BTreeMap<Id, Result<Arc<crate::netlist::Netlist>>>,
    /// Each design's occurrences as a board reads them (ryueda 21.C).
    occs: BTreeMap<Id, Arc<crate::board::occ::Held>>,
    /// Each design's idiom parts and the pins they serve (ryueda 16.H):
    /// finding them builds every block's schematic.
    served: BTreeMap<Id, Arc<crate::board::picmd::HeldServed>>,
    /// Each design's parts' marks (ryueda 16.H): pin 1, cathode or plus.
    marks: BTreeMap<Id, Arc<crate::board::document::marks::Held>>,
    /// Each design's nets by every form that names them, from its
    /// netlist in `nets` (ryueda 25.A).
    index: BTreeMap<Id, Arc<crate::netref::Index>>,
    /// Each design's nets' levels (ryueda 27.B, #1975): the one part a
    /// write that only renames nets carries ([`Project::carry_levels`]).
    levels: BTreeMap<Id, Arc<crate::netlist::DesignLevels>>,
}

impl Memo {
    fn maps(&self) -> std::sync::MutexGuard<'_, MemoMaps> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn get(&self, design: &Id) -> Option<Result<Arc<crate::netlist::Netlist>>> {
        self.maps().nets.get(design).cloned()
    }

    pub(crate) fn put(&self, design: &Id, n: Result<Arc<crate::netlist::Netlist>>) {
        self.maps().nets.entry(design.clone()).or_insert(n);
    }

    pub(crate) fn occs(&self, design: &Id) -> Option<Arc<crate::board::occ::Held>> {
        self.maps().occs.get(design).cloned()
    }

    pub(crate) fn put_occs(&self, design: &Id, h: Arc<crate::board::occ::Held>) {
        self.maps().occs.insert(design.clone(), h);
    }

    pub(crate) fn served(&self, design: &Id) -> Option<Arc<crate::board::picmd::HeldServed>> {
        self.maps().served.get(design).cloned()
    }

    pub(crate) fn put_served(&self, design: &Id, h: Arc<crate::board::picmd::HeldServed>) {
        self.maps().served.insert(design.clone(), h);
    }

    pub(crate) fn marks(&self, design: &Id) -> Option<Arc<crate::board::document::marks::Held>> {
        self.maps().marks.get(design).cloned()
    }

    pub(crate) fn put_marks(&self, design: &Id, h: Arc<crate::board::document::marks::Held>) {
        self.maps().marks.insert(design.clone(), h);
    }

    pub(crate) fn index(&self, design: &Id) -> Option<Arc<crate::netref::Index>> {
        self.maps().index.get(design).cloned()
    }

    pub(crate) fn put_index(&self, design: &Id, x: Arc<crate::netref::Index>) {
        self.maps().index.insert(design.clone(), x);
    }

    pub(crate) fn levels(&self, design: &Id) -> Option<Arc<crate::netlist::DesignLevels>> {
        self.maps().levels.get(design).cloned()
    }

    pub(crate) fn put_levels(&self, design: Id, l: Arc<crate::netlist::DesignLevels>) {
        self.maps().levels.insert(design, l);
    }

    /// The same memo, shared: only for a project whose design is this
    /// one's.
    fn share(&self) -> Memo {
        Memo(Arc::clone(&self.0))
    }
}

impl Clone for Memo {
    fn clone(&self) -> Memo {
        Memo::default()
    }
}
impl std::fmt::Debug for Memo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Memo")
    }
}

/// A project's design, held by pointer (ryueda 21.B): what a board's kept
/// pieces were built against. A project [`DesignToken::holds`] shares
/// it, as one carried by a board write does.
#[derive(Clone)]
pub struct DesignToken {
    libraries: Arc<BTreeMap<String, Result<Library>>>,
    pinned: Arc<PinnedMap>,
    conn: Arc<Connectivity>,
}

impl DesignToken {
    pub fn of(p: &Project) -> DesignToken {
        DesignToken {
            libraries: Arc::clone(&p.libraries),
            pinned: Arc::clone(&p.pinned),
            conn: Arc::clone(&p.conn),
        }
    }

    /// Whether `p` holds this very design ([`Project::shares_design`]).
    pub fn holds(&self, p: &Project) -> bool {
        Arc::ptr_eq(&self.libraries, &p.libraries)
            && Arc::ptr_eq(&self.conn, &p.conn)
            && Arc::ptr_eq(&self.pinned, &p.pinned)
    }
}

impl std::fmt::Debug for DesignToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DesignToken")
    }
}

/// [`Project::board_faults`] in the order it concatenates them.
#[derive(Clone, Debug, Default)]
pub(crate) struct BoardFaultParts {
    /// Each entry of `boards/`'s own faults, by its name.
    pub loaded: BTreeMap<String, Vec<Fault>>,
    /// The project's presets' and imports' faults.
    pub rest: Vec<Fault>,
    /// Each board's faults judged against the project.
    pub judged: BTreeMap<Id, Judged>,
}

/// A board's faults judged against the project, in the order
/// [`Project::board_faults`] lists them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Judged {
    /// Its design and preset, if the project lacks them; its rules and
    /// pours against its preset.
    pub head: Vec<Fault>,
    /// Each route whose net its design doesn't have, by folder (tracks,
    /// vias, pours) and ID: kept per route, so a write re-judges only the
    /// routes it wrote (ryueda 21.B).
    pub nets: BTreeMap<(u8, Id), Fault>,
}

impl BoardFaultParts {
    pub(crate) fn all(&self) -> Vec<Fault> {
        self.loaded
            .values()
            .flatten()
            .chain(&self.rest)
            .chain(
                self.judged
                    .values()
                    .flat_map(|j| j.head.iter().chain(j.nets.values())),
            )
            .cloned()
            .collect()
    }
}

/// The organisation's style: the library project `schematic.style_from`
/// names, and its `style.json` as read.
#[derive(Clone, Debug)]
pub struct OrgStyle {
    pub alias: String,
    /// The file, relative to this project (`../org/style.json`).
    pub path: String,
    pub style: Loaded<crate::style::Style>,
}

fn read_style(bytes: &[u8], path: &str) -> Result<crate::style::Style> {
    doc::read::<crate::style::Style>(bytes, path, crate::style::KIND, crate::style::FORMAT).map_err(
        |e| {
            if e.code == Code::FormatTooNew {
                e
            } else {
                Error::new(Code::StyleInvalid, e.message.clone()).with("path", path)
            }
        },
    )
}

/// The nearest folder at or above `start` holding a `ryueda.json`.
pub fn find_root(start: &Path) -> Result<PathBuf> {
    let start = plain(start.canonicalize().map_err(|e| Error::io(start, &e))?);
    start
        .ancestors()
        .find(|d| d.join(MANIFEST).is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            Error::new(
                Code::ProjectNotFound,
                format!(
                    "no {MANIFEST} in {} or any folder above it; run `ryueda init` or pass -C <dir>",
                    start.display()
                ),
            )
            .with("path", &start)
        })
}

/// A reference's text: `lib/<alias>/<kind>/<id>`.
pub fn ref_text(alias: &str, kind: ObjKind, id: &Id) -> String {
    format!("lib/{alias}/{}/{id}", kind.as_str())
}

impl Project {
    /// Loads the project at `root` from `src`, with its aliases resolved
    /// as [`resolve`] found them.
    pub fn load_from(
        root: &Path,
        src: &dyn Source,
        aliases: &BTreeMap<Id, Result<String>>,
        pins: &dyn crate::pin::Resolve,
    ) -> Result<Project> {
        let bytes = src.read(MANIFEST)?.ok_or_else(|| {
            Error::new(
                Code::ProjectNotFound,
                format!("{} has no {MANIFEST}", root.display()),
            )
            .with("path", root)
        })?;
        let manifest = Manifest::read(&bytes)?;
        let erc = src.read(ERC)?;
        let lint = src.read(LINT)?;
        let parts = src.read(PARTS)?;
        let style = src.read(STYLE)?;
        let stage = crate::profile::stage("load.design");
        let mut conn = design::load(src)?;
        drop(stage);
        // Presets before boards: a board on a project preset judges its
        // routes on that preset's copper layers (#1617).
        let (presets, preset_faults) = crate::board::preset::load(src)?;
        let stage = crate::profile::stage("load.boards");
        let (boards, board_loads) = crate::board::load::load_parts(src, &presets)?;
        drop(stage);
        let _stage = crate::profile::stage("load.rest");
        let mut board_rest = preset_faults;
        // Design imports' records (design 1145): their faults beside the
        // boards' as the presets' are.
        let (imports, import_faults) = crate::import::record::load(src)?;
        board_rest.extend(import_faults);
        let (sims, sim_faults) = crate::sim::bench::load(src)?;
        let (checklists, mut review_faults) = crate::dreview::checklist::load(src)?;
        let (reviews, record_faults) = crate::dreview::record::load(src)?;
        review_faults.extend(record_faults);
        // Comments (ryueda 19.A) are read, never hashed into the revision.
        let (comments, comment_faults) = crate::comment::load(src)?;
        let (rules, rule_faults, rules_digest) =
            crate::rulelang::rule::load(src, crate::rulelang::rule::DIR)?;
        let mut h = blake3::Hasher::new();
        h.update(b"ryueda.project.1");
        design::piece(&mut h, &bytes);
        match &erc {
            Some(e) => design::piece(&mut h, e),
            None => {
                h.update(b"-");
            }
        }
        h.update(&conn.top);
        // Only a project with lint preferences hashes them, so others'
        // revisions are as they were.
        if let Some(l) = &lint {
            h.update(b"ryueda.lint");
            design::piece(&mut h, l);
        }
        // Likewise its schematic rules (ryueda 18.D).
        if let Some(d) = &rules_digest {
            h.update(b"ryueda.rules");
            h.update(d.as_bytes());
        }
        // Likewise its sourcing.
        if let Some(b) = &parts {
            h.update(b"ryueda.parts");
            design::piece(&mut h, b);
        }
        // And its style (plan 2.E).
        if let Some(b) = &style {
            h.update(b"ryueda.style");
            design::piece(&mut h, b);
        }
        // And its own presets (design 924), when it has any.
        if !presets.is_empty() {
            h.update(b"ryueda.presets");
            for id in presets.keys() {
                let path = join(crate::board::preset::PRESETS, &format!("{id}.json"));
                design::piece(&mut h, id.as_str().as_bytes());
                design::piece(&mut h, &src.read(&path)?.unwrap_or_default());
            }
        }
        // And its imports' records (design 1145), when it has any.
        if !imports.is_empty() {
            h.update(b"ryueda.imports");
            for id in imports.keys() {
                let path = crate::import::record::path_of(id);
                design::piece(&mut h, id.as_str().as_bytes());
                design::piece(&mut h, &src.read(&path)?.unwrap_or_default());
            }
        }
        // And its testbenches (design 1144), when it has any, so a
        // project without them keeps its revision.
        if !sims.is_empty() {
            h.update(b"ryueda.sims");
            for id in sims.keys() {
                let path = crate::sim::bench::path_of(id);
                design::piece(&mut h, id.as_str().as_bytes());
                design::piece(&mut h, &src.read(&path)?.unwrap_or_default());
            }
        }
        // And design review's files (ryueda 12.F), when it has any.
        let mut reviewed: Option<blake3::Hasher> = None;
        if !checklists.is_empty() || !reviews.is_empty() {
            h.update(b"ryueda.review");
            for id in checklists.keys() {
                let path = crate::dreview::checklist::path_of(id);
                design::piece(&mut h, path.as_bytes());
                design::piece(&mut h, &src.read(&path)?.unwrap_or_default());
            }
            reviewed = Some(h.clone());
            for id in reviews.keys() {
                let path = crate::dreview::record::path_of(id);
                design::piece(&mut h, path.as_bytes());
                design::piece(&mut h, &src.read(&path)?.unwrap_or_default());
            }
        }
        let reviewed = reviewed.unwrap_or_else(|| h.clone()).finalize().to_hex()[..32].to_owned();
        let revision = h.finalize().to_hex()[..32].to_owned();
        let mut lint_board = crate::board::lint::Prefs::default();
        let lint = match &lint {
            None => Loaded {
                item: Ok(ryusch::lint::Prefs::default()),
                faults: Vec::new(),
            },
            Some(bytes) => match crate::lint::read(bytes) {
                Ok((mut c, board)) => {
                    crate::lint::upgrade(&mut c);
                    let mut faults: Vec<Fault> = crate::lint::check(&c)
                        .into_iter()
                        .map(|f| f.with("path", LINT))
                        .collect();
                    faults.extend(board.check_in(
                        crate::board::lint::Layer::Project,
                        LINT,
                        "/board",
                    ));
                    if manifest.project_kind == ProjectKind::Library && !board.is_empty() {
                        faults.push(
                            Fault::error(
                                Code::InvalidDocument,
                                "a library doesn't tune the built-in board rules: its own rules are for its parts, and an organisation's preferences are its style's lint.board",
                            )
                            .with("path", LINT)
                            .with("pointer", "/board"),
                        );
                    }
                    lint_board = board;
                    Loaded {
                        faults,
                        item: Ok(c),
                    }
                }
                Err(e) => Loaded {
                    item: Err(e),
                    faults: Vec::new(),
                },
            },
        };
        let parts = match &parts {
            None => Loaded {
                item: Ok(crate::sourcing::Config::default()),
                faults: Vec::new(),
            },
            Some(bytes) => match doc::read::<crate::sourcing::Config>(
                bytes,
                PARTS,
                crate::sourcing::KIND,
                crate::sourcing::FORMAT,
            ) {
                Ok(c) => Loaded {
                    faults: c
                        .check()
                        .into_iter()
                        .map(|f| f.with("path", PARTS))
                        .collect(),
                    item: Ok(c),
                },
                Err(e) => Loaded {
                    item: Err(e),
                    faults: Vec::new(),
                },
            },
        };
        let erc = match &erc {
            None => Loaded {
                item: Ok(crate::erc::Config::default()),
                faults: Vec::new(),
            },
            Some(bytes) => match doc::read::<crate::erc::Config>(
                bytes,
                ERC,
                crate::erc::KIND,
                crate::erc::FORMAT,
            ) {
                Ok(c) => Loaded {
                    faults: c.check().into_iter().map(|f| f.with("path", ERC)).collect(),
                    item: Ok(c),
                },
                Err(e) => Loaded {
                    item: Err(e),
                    faults: Vec::new(),
                },
            },
        };
        let mut libraries = BTreeMap::new();
        libraries.insert(SELF.to_owned(), library::load(src, SELF, ""));
        for alias in manifest.libraries.keys() {
            let lib = match aliases.get(alias) {
                Some(Ok(base)) => library::load(src, alias.as_str(), base),
                Some(Err(e)) => Err(e.clone()),
                None => {
                    Err(missing(&format!("library {alias} isn't resolved")).with("alias", alias))
                }
            };
            libraries.insert(alias.to_string(), lib);
        }
        let lock = src
            .read(LOCK)?
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| crate::canonical::parse(&t).ok())
            .and_then(|v| ryu_doc::lock::Lock::from_json_as(&v, LOCK_KIND).ok());
        let mut pinned = BTreeMap::new();
        for (alias, a) in &manifest.libraries {
            for (c, label) in &a.labels {
                pinned.insert(
                    (alias.to_string(), c.clone()),
                    pins.pin(root, alias, a, c, label, lock.as_ref()),
                );
            }
        }
        let org_style = manifest.schematic.style_from.as_ref().map(|alias| {
            // A library in another repository has no working tree: its
            // style is read at the commit the lock pins (#1472).
            if let Some(a) = manifest.libraries.get(alias).filter(|a| a.is_foreign()) {
                let path = format!("@{alias}/{STYLE}");
                let commit = a
                    .project
                    .as_ref()
                    .and_then(|p| lock.as_ref()?.projects.get(p)?.style.clone());
                let item = match commit {
                    None => Err(Error::new(
                        Code::StyleInvalid,
                        format!(
                            "{alias} is in another repository and its style isn't pinned; `ryueda lib pin {alias} --style` pins it"
                        ),
                    )
                    .with("path", MANIFEST)
                    .with("pointer", "/schematic/style_from")),
                    Some(c) => match pins.file_at(root, a, &c, STYLE) {
                        Ok(Some(b)) => read_style(&b, &path),
                        Ok(None) => Err(Error::new(
                            Code::StyleInvalid,
                            format!("{alias}'s project has no {STYLE} at {c}"),
                        )
                        .with("path", &path)),
                        Err(e) => Err(e),
                    },
                };
                return OrgStyle {
                    alias: alias.to_string(),
                    path,
                    style: Loaded {
                        item,
                        faults: Vec::new(),
                    },
                };
            }
            let base = libraries
                .get(alias.as_str())
                .and_then(|l| l.as_ref().ok())
                .map(|l| l.base.clone());
            let path = join(&base.clone().unwrap_or_default(), STYLE);
            let item = match base {
                None => Err(Error::new(
                    Code::StyleInvalid,
                    format!(
                        "schematic.style_from names {alias}, which isn't a usable library alias"
                    ),
                )
                .with("path", MANIFEST)
                .with("pointer", "/schematic/style_from")),
                Some(_) => match src.read(&path) {
                    Ok(Some(b)) => read_style(&b, &path),
                    Ok(None) => Err(Error::new(
                        Code::StyleInvalid,
                        format!("{alias}'s project has no {STYLE}"),
                    )
                    .with("path", &path)),
                    Err(e) => Err(e),
                },
            };
            OrgStyle {
                alias: alias.to_string(),
                path,
                style: Loaded {
                    item,
                    faults: Vec::new(),
                },
            }
        });
        let style = Loaded {
            item: match &style {
                None => Ok(crate::style::Style::default()),
                Some(b) => read_style(b, STYLE),
            },
            faults: Vec::new(),
        };
        let mut p = Project {
            root: root.to_path_buf(),
            manifest,
            revision,
            reviewed,
            libraries: Arc::new(libraries),
            pinned: Arc::new(pinned),
            conn: Arc::default(),
            erc,
            lint,
            lint_board,
            parts,
            style,
            org_style,
            boards,
            board_faults: Vec::new(),
            presets,
            imports,
            sims,
            sim_faults,
            checklists,
            reviews,
            review_faults,
            comments,
            comment_faults,
            rules,
            rule_faults,
            board_parts: BoardFaultParts::default(),
            memo: Memo::default(),
        };
        let builtin = crate::style::builtin();
        let org_palette: Vec<String> = p
            .org_style
            .as_ref()
            .and_then(|o| o.style.item.as_ref().ok())
            .map(|s| s.palette.keys().cloned().collect())
            .unwrap_or_default();
        let own_palette: Vec<String> = p
            .style
            .item
            .as_ref()
            .map(|s| s.palette.keys().cloned().collect())
            .unwrap_or_default();
        let known = |n: &str| {
            builtin.palette.contains_key(n)
                || org_palette.iter().any(|x| x == n)
                || own_palette.iter().any(|x| x == n)
        };
        if let Some(o) = &mut p.org_style
            && let Ok(s) = &o.style.item
        {
            o.style.faults = s
                .check(crate::style::Layer::Organisation, &known)
                .into_iter()
                .map(|f| f.with("path", &o.path))
                .collect();
        }
        let own_layer = crate::style::own_layer(&p);
        if let Ok(s) = &p.style.item {
            p.style.faults = s
                .check(own_layer, &known)
                .into_iter()
                .map(|f| f.with("path", STYLE))
                .collect();
        };
        p.judge_components();
        conn.judge(&|r| p.libcomp(SELF, r).map(drop));
        if p.manifest.project_kind == ProjectKind::Library {
            let held = [
                (crate::conn::DESIGNS, conn.designs.is_empty()),
                (crate::conn::BLOCKS, conn.blocks.is_empty()),
                (crate::conn::RAILS, conn.rails.is_empty()),
                (crate::board::BOARDS, p.boards.is_empty()),
            ];
            for (folder, empty) in held {
                if !empty {
                    conn.faults.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!("a library project holds no {folder}"),
                        )
                        .with("path", folder),
                    );
                }
            }
        }
        p.conn = Arc::new(conn);
        let judged = p
            .boards
            .iter()
            .map(|(id, b)| (id.clone(), p.judge_board(id, b, None)))
            .collect();
        p.board_parts = BoardFaultParts {
            loaded: board_loads,
            rest: board_rest,
            judged,
        };
        p.board_faults = p.board_parts.all();
        Ok(p)
    }

    /// This project after `written` changed in `src`, which holds them
    /// (ryueda 21.B, #1126): read again only where they reach. Writes
    /// only under `boards/` carry every other part of the project, and
    /// each board they touch is carried by its written files alone
    /// ([`crate::board::load::update`]); anything else is read whole, as
    /// [`Project::load_from`] reads it. The same project either way
    /// (`tests/board_props.rs` holds this).
    pub fn with_writes(
        &self,
        src: &dyn Source,
        written: &[&str],
        aliases: &BTreeMap<Id, Result<String>>,
        pins: &dyn crate::pin::Resolve,
    ) -> Result<Project> {
        match self.with_board_writes(src, written)? {
            Some(p) => Ok(p),
            None => Project::load_from(&self.root, src, aliases, pins),
        }
    }

    /// Takes `before`'s levels, where this project is `before` after
    /// `written` and the write only renamed nets (ryueda 27.B, #1975): a
    /// level comes from rails, pins and occurrences, never from a net's
    /// name, so none can have changed. A block's drawing, laid out again
    /// with the rename, holds none of them either. Anything else written,
    /// a library read differently, or a design that has a fault now
    /// carries nothing, and is worked out afresh when it's asked. The
    /// netlists are never carried: they hold the names.
    pub(crate) fn carry_levels(&self, before: &Project, written: &[&str]) {
        let kept: Vec<_> = {
            let m = before.memo.maps();
            m.levels
                .iter()
                .map(|(d, l)| (d.clone(), Arc::clone(l)))
                .collect()
        };
        if kept.is_empty()
            || !written.iter().all(|w| self.renames_only(before, w))
            || !self.same_libraries(before)
        {
            return;
        }
        for (design, levels) in kept {
            if crate::netlist::faults(self, &design).is_empty() {
                self.memo.put_levels(design, levels);
            }
        }
    }

    /// Whether the file `path` is a net both projects read, the same but
    /// for its name, or a block's drawing.
    fn renames_only(&self, before: &Project, path: &str) -> bool {
        let mut parts = path.split('/');
        let (Some(crate::conn::BLOCKS), Some(block)) = (parts.next(), parts.next()) else {
            return false;
        };
        let Ok(block) = Id::parse(block, "block") else {
            return false;
        };
        let (Some(was), Some(now)) = (before.conn.blocks.get(&block), self.conn.blocks.get(&block))
        else {
            return false;
        };
        if path == crate::schem::layout_path(&block) {
            return true;
        }
        let (Some(crate::conn::NETS), Some(file), None) =
            (parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        let Some(id) = file
            .strip_suffix(".json")
            .and_then(|i| Id::parse(i, "net").ok())
        else {
            return false;
        };
        let read = |b: &crate::design::BlockFiles| {
            b.nets.get(&id).and_then(|n| n.item.as_ref().ok()).cloned()
        };
        match (read(was), read(now)) {
            (Some(was), Some(now)) => {
                crate::conn::Net {
                    name: now.name.clone(),
                    ..was
                } == now
            }
            _ => false,
        }
    }

    /// Whether every library and pinned component reads as `other`'s do.
    fn same_libraries(&self, other: &Project) -> bool {
        self.libraries.len() == other.libraries.len()
            && self
                .libraries
                .iter()
                .zip(other.libraries.iter())
                .all(|(a, b)| {
                    a.0 == b.0
                        && match (a.1, b.1) {
                            (Ok(a), Ok(b)) => a.revision == b.revision && a.base == b.base,
                            (Err(a), Err(b)) => a == b,
                            _ => false,
                        }
                })
            && self.pinned.len() == other.pinned.len()
            && self.pinned.iter().zip(other.pinned.iter()).all(|(a, b)| {
                a.0 == b.0
                    && match (a.1, b.1) {
                        (Ok(a), Ok(b)) => a.commit == b.commit && a.content == b.content,
                        (Err(a), Err(b)) => a == b,
                        _ => false,
                    }
            })
    }

    /// Whether `other` holds this project's design as this one does,
    /// shared: true for a project [`Project::with_board_writes`] carried
    /// from this one (or the other way round), which differ only in
    /// their boards.
    pub fn shares_design(&self, other: &Project) -> bool {
        Arc::ptr_eq(&self.libraries, &other.libraries)
            && Arc::ptr_eq(&self.conn, &other.conn)
            && Arc::ptr_eq(&self.pinned, &other.pinned)
    }

    /// The errors this project has that `before` doesn't, by code, file
    /// and place ([`crate::write::added_errors`]). Where this project was
    /// carried from `before` by a board write, only the boards whose
    /// files differ and the boards' project faults are compared (ryueda
    /// 21.B): every other fault is the same value in both.
    pub fn added_errors_since(&self, before: &Project) -> Vec<Fault> {
        if !self.shares_design(before) {
            return crate::write::added_errors(&before.faults(), &self.faults());
        }
        let ids: std::collections::BTreeSet<&Id> = self
            .boards
            .iter()
            .filter(|(i, b)| {
                before
                    .boards
                    .get(*i)
                    .is_none_or(|o| o.revision != b.revision)
            })
            .map(|(i, _)| i)
            .chain(
                before
                    .boards
                    .keys()
                    .filter(|i| !self.boards.contains_key(*i)),
            )
            .collect();
        let part = |p: &Project| -> Vec<Fault> {
            ids.iter()
                .filter_map(|i| p.boards.get(*i))
                .flat_map(|b| b.faults())
                .chain(p.board_faults.iter().cloned())
                .collect()
        };
        crate::write::added_errors(&part(before), &part(self))
    }

    /// [`Project::with_writes`] where every written path is under a
    /// board's folder; `None` otherwise.
    pub fn with_board_writes(&self, src: &dyn Source, written: &[&str]) -> Result<Option<Project>> {
        // A library project holds no boards: its own fault follows them.
        if self.manifest.project_kind == ProjectKind::Library {
            return Ok(None);
        }
        let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for path in written {
            let Some((name, rel)) = path
                .strip_prefix("boards/")
                .and_then(|r| r.split_once('/'))
                .filter(|(n, r)| !n.is_empty() && !r.is_empty())
            else {
                return Ok(None);
            };
            by.entry(name).or_default().push(rel);
        }
        if by.is_empty() {
            return Ok(None);
        }
        let _s = crate::profile::stage("proposed.boards");
        let mut p = self.clone();
        p.memo = self.memo.share();
        for (name, rels) in by {
            let id = Id::parse(name, "board").ok();
            let carried = match id.as_ref().and_then(|i| self.boards.get(i)) {
                Some(old) => crate::board::load::update(src, old, &rels, &self.presets)?,
                None => None,
            };
            let kept = carried.is_some();
            match carried {
                Some(b) => {
                    p.boards.insert(b.id.clone(), b);
                }
                None => {
                    // The entry read whole, as `boards/` lists it now.
                    if let Some(id) = &id {
                        p.boards.remove(id);
                    }
                    p.board_parts.loaded.remove(name);
                    let kind = src
                        .list(crate::board::BOARDS)?
                        .into_iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, k)| k);
                    if let Some(kind) = kind {
                        let (b, f) =
                            crate::board::load::load_entry(src, name, kind, &self.presets)?;
                        p.board_parts.loaded.insert(name.to_owned(), f);
                        if let Some(b) = b {
                            p.boards.insert(b.id.clone(), b);
                        }
                    }
                }
            }
            if let Some(id) = &id {
                match p.boards.get(id) {
                    Some(b) => {
                        let old = self.board_parts.judged.get(id).filter(|_| kept);
                        let judged = p.judge_board(id, b, old.map(|o| (o, rels.as_slice())));
                        p.board_parts.judged.insert(id.clone(), judged);
                    }
                    None => {
                        p.board_parts.judged.remove(id);
                    }
                }
            }
        }
        p.board_faults = p.board_parts.all();
        Ok(Some(p))
    }

    /// Board `id`'s faults judged against the project: a design or preset
    /// it names that isn't there, its rules and pours against its preset,
    /// and its routes' nets against its design's (ryueda 21.B: apart, so
    /// a board write re-judges only its board). With `carry`, the board's
    /// faults before writes to the paths given (within its folder), and
    /// the design unchanged since: only the written routes' nets are
    /// judged again.
    fn judge_board(
        &self,
        id: &Id,
        b: &crate::board::load::BoardFiles,
        carry: Option<(&Judged, &[&str])>,
    ) -> Judged {
        let p = self;
        let mut out = Vec::new();
        if let Ok(board) = &b.board.item
            && !p.conn.designs.contains_key(&board.design)
        {
            out.push(
                Fault::error(
                    Code::BoardDesignNotFound,
                    format!(
                        "board {id} names design {}, which the project doesn't have",
                        board.design
                    ),
                )
                .with("path", crate::board::file::board_path(id))
                .with("pointer", "/design"),
            );
        }
        if let Ok(board) = &b.board.item
            && crate::board::preset::resolve(p, &board.preset).is_none()
        {
            out.push(
                Fault::error(
                    Code::BoardPresetNotFound,
                    format!(
                        "board {id} names preset {}, which is neither built in nor the project's; presets are {}",
                        board.preset,
                        crate::board::preset::names_in(p)
                    ),
                )
                .with("path", crate::board::file::board_path(id))
                .with("pointer", "/preset"),
            );
        }
        if let (Ok(board), Some(rules)) = (&b.board.item, &b.rules)
            && let Ok(r) = &rules.item
            && let Some(preset) = crate::board::preset::resolve(p, &board.preset)
        {
            let classes: std::collections::BTreeSet<Id> = p.conn.classes.keys().cloned().collect();
            let path = join(&crate::board::file::board_dir(id), crate::board::RULES_FILE);
            for f in crate::board::rules::judge(
                r,
                &preset,
                &classes,
                crate::board::stackup::of(&p.presets, board).copper(),
            ) {
                out.push(f.with("path", &path));
            }
        }
        // Its lint's scopes against what the board has, and the settings a
        // stronger layer holds (ryueda 16.I).
        if let (Ok(board), Some(l)) = (&b.board.item, &b.lint)
            && let Ok(own) = &l.item
        {
            out.extend(crate::board::lint::scoped::judge(
                p,
                b,
                own,
                crate::board::stackup::of(&p.presets, board).copper(),
            ));
        }
        if let Ok(board) = &b.board.item
            && let Some(preset) = crate::board::preset::resolve(p, &board.preset)
        {
            for (pid, pour) in &b.pours {
                let Ok(pour) = &pour.item else { continue };
                let path = crate::board::file::route_path(id, crate::board::file::POURS, pid);
                for f in crate::board::pour::floors(pour, &preset) {
                    out.push(f.with("path", &path));
                }
            }
        }
        // Match groups' nets and pairs against the design's (ryueda 16.F),
        // only for boards whose rules hold any.
        if let (Ok(board), Some(rules)) = (&b.board.item, &b.rules)
            && let Ok(r) = &rules.item
            && !r.match_groups.is_empty()
            && p.conn.designs.contains_key(&board.design)
            && let Ok(n) = crate::netlist::flattened(p, &board.design)
        {
            let nets: std::collections::BTreeSet<String> = n
                .nets
                .iter()
                .map(|x| crate::board::occ::local(&board.design, &x.id))
                .collect();
            let pair_of = crate::board::rules::NetTerms::of(&n).pair_of;
            let path = join(&crate::board::file::board_dir(id), crate::board::RULES_FILE);
            for (gid, g) in &r.match_groups {
                let at = format!("/match_groups/{gid}");
                for f in crate::board::rules::members(g, &nets, &pair_of, &at).1 {
                    out.push(f.with("path", &path));
                }
            }
        }
        // Route nets against the design's flattened nets: only for
        // boards with routes, and only when the design flattens (its
        // own faults say why when it doesn't).
        if let Ok(board) = &b.board.item
            && p.conn.designs.contains_key(&board.design)
            && (!b.tracks.is_empty() || !b.vias.is_empty() || !b.pours.is_empty())
            && let Ok(n) = crate::netlist::flattened(p, &board.design)
        {
            let nets: std::collections::HashSet<String> = n
                .nets
                .iter()
                .map(|x| crate::board::occ::local(&board.design, &x.id))
                .collect();
            let net_of = |rank: u8, rid: &Id| -> Option<&String> {
                match rank {
                    0 => b.tracks.get(rid)?.item.as_ref().ok().map(|t| &t.net),
                    1 => b.vias.get(rid)?.item.as_ref().ok().map(|v| &v.net),
                    _ => b.pours.get(rid)?.item.as_ref().ok().map(|x| &x.net),
                }
            };
            let fault = |rank: u8, rid: &Id, net: &str| {
                let folder = [
                    crate::board::TRACKS,
                    crate::board::VIAS,
                    crate::board::file::POURS,
                ][rank as usize];
                Fault::error(
                    Code::BoardNetNotFound,
                    format!(
                        "board {id}'s {folder} {rid} names net {net}, which design {} doesn't have; `ryueda netlist` lists its nets",
                        board.design
                    ),
                )
                .with("path", crate::board::file::route_path(id, folder, rid))
                .with("pointer", "/net")
            };
            let mut judged = carry.map(|(o, _)| o.nets.clone()).unwrap_or_default();
            let mut judge = |rank: u8, rid: &Id| {
                judged.remove(&(rank, rid.clone()));
                if let Some(net) = net_of(rank, rid)
                    && !nets.contains(net)
                {
                    judged.insert((rank, rid.clone()), fault(rank, rid, net));
                }
            };
            match carry {
                Some((_, written)) => {
                    for rel in written {
                        let Some((folder, name)) = rel.split_once('/') else {
                            continue;
                        };
                        let rank = match folder {
                            crate::board::TRACKS => 0,
                            crate::board::VIAS => 1,
                            crate::board::file::POURS => 2,
                            _ => continue,
                        };
                        let Some(rid) = name
                            .strip_suffix(".json")
                            .and_then(|s| Id::parse(s, "route").ok())
                        else {
                            continue;
                        };
                        judge(rank, &rid);
                    }
                }
                None => {
                    for rid in b.tracks.keys() {
                        judge(0, rid);
                    }
                    for rid in b.vias.keys() {
                        judge(1, rid);
                    }
                    for rid in b.pours.keys() {
                        judge(2, rid);
                    }
                }
            }
            return Judged {
                head: out,
                nets: judged,
            };
        }
        Judged {
            head: out,
            nets: BTreeMap::new(),
        }
    }

    /// Loads the project in its folder.
    pub fn load(root: &Path) -> Result<Project> {
        let bytes =
            std::fs::read(root.join(MANIFEST)).map_err(|e| Error::io(&root.join(MANIFEST), &e))?;
        let aliases = resolve(root, &Manifest::read(&bytes)?);
        Project::load_from(
            root,
            &crate::source::Folder(root),
            &aliases,
            &crate::pin::Pins::default(),
        )
    }

    /// The library `alias` names, or why it can't be used.
    /// The standards that judge library `alias`'s symbols, and where they
    /// come from (the alias whose file they are, or `built_in`): the
    /// library's own `standards.json`, else the organisation's when its
    /// style pins them (plan 2.E), else this project's own, else the
    /// built-in standards, whose resistor shape follows `lint.json`'s
    /// `prefer.resistor`. A file that doesn't read, or fails its checks,
    /// judges nothing: its fault is the answer (`standards_invalid`).
    pub fn standards_for(&self, alias: &str) -> Result<(crate::standards::Standards, String)> {
        self.standards_with(alias, &crate::lint::prefs(self))
    }

    /// [`Project::standards_for`] under lint preferences `prefs` (what
    /// `lint configure --dry-run` tries).
    pub fn standards_with(
        &self,
        alias: &str,
        prefs: &ryusch::lint::Prefs,
    ) -> Result<(crate::standards::Standards, String)> {
        use crate::standards::{Shapes, Standards};
        let own = |a: &str| -> Result<Option<Standards>> {
            let Some(st) = &self.library(a)?.standards else {
                return Ok(None);
            };
            let s = st.item.as_ref().map_err(|e| e.clone())?;
            if let Some(f) = st.faults.iter().find(|f| f.is_error()) {
                return Err(f.error.clone());
            }
            Ok(Some(s.clone()))
        };
        if let Some(s) = own(alias)? {
            return Ok((s, alias.to_owned()));
        }
        // The organisation's pinned standards take the project's own place
        // (plan 2.E; plan 2.D's question 444).
        if let Some(o) = &self.org_style
            && o.style.item.as_ref().is_ok_and(|s| s.standards)
            && let Some(s) = own(&o.alias)?
        {
            return Ok((s, o.alias.clone()));
        }
        if alias != SELF
            && let Some(s) = own(SELF)?
        {
            return Ok((s, SELF.to_owned()));
        }
        let mut s = Standards::default();
        if prefs.prefer.resistor == ryusch::lint::ResistorStyle::Iec {
            s.shapes = Shapes::Iec;
        }
        Ok((s, "built_in".to_owned()))
    }

    pub fn library(&self, alias: &str) -> Result<&Library> {
        match self.libraries.get(alias) {
            Some(Ok(l)) => Ok(l),
            Some(Err(e)) => Err(e.clone()),
            None => Err(Error::new(
                Code::LibraryMissing,
                format!("the project names no library {alias}"),
            )
            .with("alias", alias)),
        }
    }

    /// The library a reference from a file in library `from` reaches: its
    /// own when it names none or `self` (as its own project reads it). A
    /// library project's files name only their own library.
    fn reached(&self, from: &str, r: &LibRef) -> Result<&Library> {
        let named = r.library.as_ref().map(Id::as_str).filter(|l| *l != SELF);
        let to = named.unwrap_or(from);
        let nested = from != SELF || self.manifest.project_kind == ProjectKind::Library;
        if nested && named.is_some() {
            return Err(Error::new(
                Code::LibraryNested,
                format!("a library project's files name only their own library, not {to}"),
            )
            .with("library", to));
        }
        self.library(to)
    }

    fn object<'a, T>(
        &self,
        lib: &'a Library,
        map: &'a BTreeMap<Id, Loaded<T>>,
        kind: ObjKind,
        id: &Id,
    ) -> Result<&'a T> {
        let at = ref_text(&lib.alias, kind, id);
        match map.get(id) {
            Some(Loaded { item: Ok(t), .. }) => Ok(t),
            Some(Loaded { item: Err(e), .. }) => Err(e.clone().with("reference", &at)),
            None => Err(
                Error::new(Code::NotFound, format!("{at} isn't in the library"))
                    .with("reference", &at),
            ),
        }
    }

    /// The symbol a file in library `from` names.
    pub fn symbol(&self, from: &str, r: &LibRef) -> Result<&Symbol> {
        let lib = self.reached(from, r)?;
        self.object(lib, &lib.symbols, ObjKind::Symbol, &r.id)
    }

    /// The library component a file in library `from` names (a design's
    /// files are `self`'s): a pinned one as its label has it.
    pub fn libcomp(&self, from: &str, r: &LibRef) -> Result<&LibComp> {
        let lib = if from == SELF {
            self.home(r)?
        } else {
            self.reached(from, r)?
        };
        self.object(lib, &lib.components, ObjKind::Libcomp, &r.id)
    }

    /// A pinned placement's own library, as its label has it (or why it
    /// can't be read); `None` when `of` isn't pinned.
    fn pinned_library(&self, of: &LibRef) -> Option<Result<&Library>> {
        let alias = of.library.as_ref().filter(|a| a.as_str() != SELF)?;
        let p = self.pinned.get(&(alias.to_string(), of.id.clone()))?;
        Some(
            p.as_ref()
                .map(|p| &p.library)
                .map_err(|e| e.clone().with("alias", alias).with("component", &of.id)),
        )
    }

    /// The library a placement `of` (a design's reference) reads from: a
    /// pinned component's own, as its label has it; else the alias's at
    /// `working`, or `self`.
    pub fn home(&self, of: &LibRef) -> Result<&Library> {
        match self.pinned_library(of) {
            Some(lib) => lib,
            None => self.reached(SELF, of),
        }
    }

    /// The symbol placed component `of` names (`r`, from its library).
    pub fn placed_symbol(&self, of: &LibRef, r: &LibRef) -> Result<&Symbol> {
        match self.pinned_library(of) {
            Some(lib) => {
                let lib = lib?;
                self.object(lib, &lib.symbols, ObjKind::Symbol, &r.id)
            }
            None => self.symbol(of.library.as_ref().map_or(SELF, Id::as_str), r),
        }
    }

    /// A footprint placed component `of` lists (`r`, from its library).
    pub fn placed_footprint(&self, of: &LibRef, r: &LibRef) -> Result<&Footprint> {
        self.placed_footprint_in(of, r).map(|(f, _)| f)
    }

    /// [`Project::placed_footprint`], with the library the footprint was
    /// read from: a pinned component's snapshot, else the library `r`
    /// names, which needn't be the component's (#1477).
    pub fn placed_footprint_in(&self, of: &LibRef, r: &LibRef) -> Result<(&Footprint, &Library)> {
        let lib = match self.pinned_library(of) {
            Some(lib) => lib?,
            None => self.reached(of.library.as_ref().map_or(SELF, Id::as_str), r)?,
        };
        Ok((
            self.object(lib, &lib.footprints, ObjKind::Footprint, &r.id)?,
            lib,
        ))
    }

    /// The footprint a file in library `from` names.
    pub fn footprint(&self, from: &str, r: &LibRef) -> Result<&Footprint> {
        let lib = self.reached(from, r)?;
        self.object(lib, &lib.footprints, ObjKind::Footprint, &r.id)
    }

    /// Gives every library component the faults its checks find against
    /// the symbol and footprints it names.
    fn judge_components(&mut self) {
        let mut found: Vec<(String, Id, Vec<Fault>)> = Vec::new();
        for (alias, lib) in self.libraries.iter() {
            let Ok(lib) = lib else { continue };
            for (id, c) in &lib.components {
                let Ok(c) = &c.item else { continue };
                let symbol = self.symbol(alias, &c.symbol);
                let footprints: Vec<Result<&Footprint>> = c
                    .footprints
                    .iter()
                    .map(|u| self.footprint(alias, &u.footprint))
                    .collect();
                let path = lib.path(ObjKind::Libcomp, id);
                let sim = crate::sim::check::check(c, symbol.as_ref().ok().copied(), lib);
                let si = crate::si::binding::check(c, symbol.as_ref().ok().copied(), lib);
                let jumper = c.judge_jumper(symbol.as_ref().ok().copied());
                let faults = c
                    .check(symbol, &footprints)
                    .into_iter()
                    .chain(c.check_data())
                    .chain(sim)
                    .chain(si)
                    .chain(jumper)
                    .map(|f| f.with("path", &path))
                    .collect();
                found.push((alias.clone(), id.clone(), faults));
            }
        }
        for (alias, id, faults) in found {
            if let Some(Ok(lib)) = Arc::make_mut(&mut self.libraries).get_mut(&alias) {
                lib.components.get_mut(&id).expect("judged").faults = faults;
            }
        }
    }

    /// Every fault of every library: unusable aliases, files that don't
    /// read, and what checks find, in library and path order.
    pub fn faults(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        for (alias, lib) in self.libraries.iter() {
            let lib = match lib {
                Ok(l) => l,
                // A library in another repository has no working library:
                // the placements that read it report it themselves.
                Err(e) if e.code == Code::LibraryForeignWorking => continue,
                Err(e) => {
                    out.push(Fault {
                        severity: Severity::Error,
                        error: e.clone().with("alias", alias),
                    });
                    continue;
                }
            };
            out.extend(lib.faults.iter().cloned());
            if let Some(st) = &lib.standards {
                if let Err(e) = &st.item {
                    out.push(Fault {
                        severity: Severity::Error,
                        error: e.clone(),
                    });
                }
                out.extend(st.faults.iter().cloned());
            }
            for kind in [ObjKind::Symbol, ObjKind::Footprint, ObjKind::Libcomp] {
                for id in lib.ids(kind) {
                    let (item, faults) = match kind {
                        ObjKind::Symbol => {
                            let l = &lib.symbols[id];
                            (l.item.as_ref().err(), &l.faults)
                        }
                        ObjKind::Footprint => {
                            let l = &lib.footprints[id];
                            (l.item.as_ref().err(), &l.faults)
                        }
                        ObjKind::Libcomp => {
                            let l = &lib.components[id];
                            (l.item.as_ref().err(), &l.faults)
                        }
                    };
                    if let Some(e) = item {
                        out.push(Fault {
                            severity: Severity::Error,
                            error: e.clone(),
                        });
                    }
                    out.extend(faults.iter().cloned());
                }
            }
            // Harness types (plan 18.C), in ID order.
            for l in lib.harnesses.values() {
                if let Err(e) = &l.item {
                    out.push(Fault {
                        severity: Severity::Error,
                        error: e.clone(),
                    });
                }
                out.extend(l.faults.iter().cloned());
            }
        }
        // How harness types nest, across libraries.
        for (key, f) in crate::harness::check_all(&crate::harness::types_of(self)) {
            // At the type's file, as the library's load names it.
            let (alias, id) = key.split_once('/').unwrap_or((SELF, &key));
            let base = match self.libraries.get(alias) {
                Some(Ok(lib)) => lib.base.clone(),
                _ => String::new(),
            };
            let dir = crate::source::join(&base, crate::library::DIR);
            let path = format!("{dir}/{}/{id}.json", crate::harness::FOLDER);
            out.push(f.with("path", path).with("alias", alias));
        }
        if let Err(e) = &self.erc.item {
            out.push(Fault {
                severity: Severity::Error,
                error: e.clone().with("path", ERC),
            });
        }
        out.extend(self.erc.faults.iter().cloned());
        if let Err(e) = &self.lint.item {
            out.push(Fault {
                severity: Severity::Error,
                error: e.clone().with("path", LINT),
            });
        }
        out.extend(self.lint.faults.iter().cloned());
        out.extend(
            crate::board::lint::Lints::under(self, Default::default()).locked(
                crate::board::lint::Layer::Project,
                LINT,
                "/board",
            ),
        );
        if let Err(e) = &self.parts.item {
            out.push(Fault {
                severity: Severity::Error,
                error: e.clone().with("path", PARTS),
            });
        }
        out.extend(self.parts.faults.iter().cloned());
        if let Err(e) = &self.style.item {
            out.push(Fault {
                severity: Severity::Error,
                error: e.clone().with("path", STYLE),
            });
        }
        out.extend(self.style.faults.iter().cloned());
        if let Some(o) = &self.org_style {
            if let Err(e) = &o.style.item {
                let e = if e.details.get("path").is_some() {
                    e.clone()
                } else {
                    e.clone().with("path", &o.path)
                };
                out.push(Fault {
                    severity: Severity::Error,
                    error: e,
                });
            }
            out.extend(o.style.faults.iter().cloned());
        }
        let layers = crate::cascade::Layers::of(self);
        for (lock, ptr) in layers.broken_locks() {
            out.push(
                Fault::error(
                    Code::StyleLocked,
                    format!("the organisation's style locks {lock}; this project's style sets it"),
                )
                .with("path", STYLE)
                .with("pointer", ptr)
                .with("lock", &lock)
                .with("organisation", layers.org_path().unwrap_or_default()),
            );
        }
        out.extend(crate::output::title_block_faults(self, &layers));
        out.extend(self.conn.faults());
        for b in self.boards.values() {
            out.extend(b.faults());
        }
        out.extend(self.board_faults.iter().cloned());
        for l in self.presets.values() {
            if let Err(e) = &l.item {
                out.push(Fault {
                    severity: Severity::Error,
                    error: e.clone(),
                });
            }
            out.extend(l.faults.iter().cloned());
        }
        out.extend(self.sim_faults.iter().cloned());
        for l in self.sims.values() {
            if let Err(e) = &l.item {
                out.push(Fault {
                    severity: Severity::Error,
                    error: e.clone(),
                });
            }
            out.extend(l.faults.iter().cloned());
        }
        out.extend(self.review_faults.iter().cloned());
        out.extend(self.comment_faults.iter().cloned());
        let errs = self
            .checklists
            .values()
            .map(|l| (l.item.as_ref().err(), &l.faults))
            .chain(
                self.reviews
                    .values()
                    .map(|l| (l.item.as_ref().err(), &l.faults)),
            )
            .chain(
                self.comments
                    .values()
                    .map(|l| (l.item.as_ref().err(), &l.faults)),
            );
        for (e, faults) in errs {
            if let Some(e) = e {
                out.push(Fault {
                    severity: Severity::Error,
                    error: e.clone(),
                });
            }
            out.extend(faults.iter().cloned());
        }
        out
    }

    /// The files a session tracks, relative to the project: the manifest,
    /// and the library folders of this project and each alias it can use.
    pub fn tracked(root: &Path) -> Vec<(String, std::fs::Metadata)> {
        let mut out = Vec::new();
        let manifest = root.join(MANIFEST);
        let Ok(meta) = std::fs::metadata(&manifest) else {
            return out;
        };
        out.push((MANIFEST.to_owned(), meta));
        for file in [ERC, LINT, PARTS, STYLE, crate::pdm::PDM_CONFIG, LOCK] {
            if let Ok(meta) = std::fs::metadata(root.join(file))
                && meta.is_file()
            {
                out.push((file.to_owned(), meta));
            }
        }
        for folder in [
            crate::conn::DESIGNS,
            crate::conn::RAILS,
            crate::conn::CLASSES,
            crate::board::preset::PRESETS,
            crate::import::record::IMPORTS,
            crate::sim::bench::SIMS,
            crate::dreview::record::REVIEW,
            crate::comment::COMMENTS,
            crate::rulelang::rule::DIR,
        ] {
            out.extend(files_of(root, folder));
        }
        out.extend(files_of(root, &crate::dreview::checklist::folder()));
        // PDM: properties, and each part's release records.
        out.extend(files_of(root, crate::pdm::PROPERTIES));
        for (part, meta) in listed(root, crate::pdm::RELEASES) {
            if meta.is_dir() {
                out.extend(files_of(root, &join(crate::pdm::RELEASES, &part)));
            }
        }
        for (block, meta) in listed(root, crate::conn::BLOCKS) {
            let dir = join(crate::conn::BLOCKS, &block);
            if !meta.is_dir() {
                out.push((dir, meta));
                continue;
            }
            for (name, meta) in listed(root, &dir) {
                let at = join(&dir, &name);
                if meta.is_dir() {
                    out.extend(files_of(root, &at));
                } else {
                    out.push((at, meta));
                }
            }
        }
        // Boards (design 732): each board's file and its placements.
        for (board, meta) in listed(root, crate::board::BOARDS) {
            let dir = join(crate::board::BOARDS, &board);
            if !meta.is_dir() {
                out.push((dir, meta));
                continue;
            }
            for (name, meta) in listed(root, &dir) {
                let at = join(&dir, &name);
                if meta.is_dir() {
                    out.extend(files_of(root, &at));
                } else {
                    out.push((at, meta));
                }
            }
        }
        let mut bases = vec![String::new()];
        if let Ok(m) = std::fs::read(&manifest)
            .map_err(drop)
            .and_then(|b| Manifest::read(&b).map_err(drop))
        {
            bases.extend(resolve(root, &m).into_values().flatten());
        }
        for base in bases {
            // `.gitattributes`, which an import writes beside a library's
            // first model, so undo takes it back too.
            let attributes = join(&base, crate::kicad::import::GITATTRIBUTES);
            if let Ok(meta) = std::fs::metadata(crate::session::path_of(root, &attributes))
                && meta.is_file()
            {
                out.push((attributes, meta));
            }
            if !base.is_empty() {
                let at = join(&base, MANIFEST);
                if let Ok(meta) = std::fs::metadata(root.join(&at)) {
                    out.push((at, meta));
                }
                // An organisation's style beside it (plan 2.E), so its
                // edits reload a session.
                let at = join(&base, STYLE);
                if let Ok(meta) = std::fs::metadata(crate::session::path_of(root, &at))
                    && meta.is_file()
                {
                    out.push((at, meta));
                }
            }
            let dir = join(&base, library::DIR);
            for (name, meta) in listed(root, &dir) {
                if meta.is_dir() {
                    let sub = join(&dir, &name);
                    out.extend(
                        listed(root, &sub)
                            .into_iter()
                            .filter(|(_, m)| m.is_file())
                            .map(|(f, m)| (join(&sub, &f), m)),
                    );
                } else if meta.is_file() {
                    out.push((join(&dir, &name), meta));
                }
            }
        }
        out
    }
}

/// The files of the folder at `rel` (relative to `root`), as paths
/// relative to `root`.
fn files_of(root: &Path, rel: &str) -> Vec<(String, std::fs::Metadata)> {
    listed(root, rel)
        .into_iter()
        .filter(|(_, m)| m.is_file())
        .map(|(f, m)| (join(rel, &f), m))
        .collect()
}

/// The entries of the folder at `rel` (relative to `root`), with their
/// metadata, sorted; none when it isn't there.
fn listed(root: &Path, rel: &str) -> Vec<(String, std::fs::Metadata)> {
    let at = rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
    let Ok(entries) = std::fs::read_dir(at) else {
        return Vec::new();
    };
    let mut out: Vec<(String, std::fs::Metadata)> = entries
        .flatten()
        .filter_map(|e| {
            // The entry's own metadata: on Windows it comes with the
            // listing, where fs::metadata opens every file, which made
            // every request's freshness scan cost tens of milliseconds
            // over a few hundred files (#981). A link is followed, as
            // fs::metadata does.
            let meta = if e.file_type().ok()?.is_symlink() {
                std::fs::metadata(e.path()).ok()?
            } else {
                e.metadata().ok()?
            };
            Some((e.file_name().to_string_lossy().into_owned(), meta))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// #981: entries are listed from the folder's own listing, a linked
    /// file with its target's metadata, a broken link left out, sorted.
    #[cfg(unix)]
    #[test]
    fn a_folders_entries_carry_their_metadata_and_links_are_followed() {
        let d = tempfile::tempdir().unwrap();
        let blocks = d.path().join("blocks");
        std::fs::create_dir_all(blocks.join("top")).unwrap();
        std::fs::write(blocks.join("b.json"), "12345").unwrap();
        std::fs::write(d.path().join("target.json"), "1234567").unwrap();
        std::os::unix::fs::symlink(d.path().join("target.json"), blocks.join("a.json")).unwrap();
        std::os::unix::fs::symlink(d.path().join("gone.json"), blocks.join("c.json")).unwrap();
        let got: Vec<(String, bool, u64)> = listed(d.path(), "blocks")
            .into_iter()
            .map(|(n, m)| (n, m.is_dir(), if m.is_file() { m.len() } else { 0 }))
            .collect();
        assert_eq!(
            got,
            [
                ("a.json".to_owned(), false, 7),
                ("b.json".to_owned(), false, 5),
                ("top".to_owned(), true, 0)
            ]
        );
    }

    #[test]
    fn the_paper_series_is_the_sizes_up_to_the_projects() {
        let s: Sheet = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(s.fit);
        assert_eq!(s.series(), vec![PaperSize::A4, PaperSize::A3]);
        let s: Sheet =
            serde_json::from_value(serde_json::json!({"size": "a2", "sizes": ["a4", "a3"]}))
                .unwrap();
        assert_eq!(
            s.series(),
            vec![PaperSize::A4, PaperSize::A3, PaperSize::A2]
        );
        let s: Sheet =
            serde_json::from_value(serde_json::json!({"size": "a4", "sizes": ["a3", "a4"]}))
                .unwrap();
        assert_eq!(
            s.series(),
            vec![PaperSize::A4],
            "none past the project's size"
        );
        let off: Sheet = serde_json::from_value(serde_json::json!({"fit": false})).unwrap();
        assert!(off.series().is_empty());
        assert_eq!(
            serde_json::to_value(Sheet::default()).unwrap(),
            serde_json::json!({"size": "a3", "orientation": "landscape"}),
            "fit and sizes at their defaults aren't written"
        );
    }
    use crate::source::write_atomic;

    pub fn pid(n: u8) -> ProjectId {
        ProjectId::from_bytes([n; 16])
    }

    /// Writes a project's manifest in `dir`.
    pub fn manifest(dir: &Path, kind: ProjectKind, libraries: &[(&str, &str)]) {
        let mut m = Manifest::new(pid(1), Unit::Mm, kind);
        for (alias, path) in libraries {
            m.libraries
                .insert(Id::parse(alias, "alias").unwrap(), Alias::local(path));
        }
        write_atomic(&dir.join(MANIFEST), m.to_text()).unwrap();
    }

    #[test]
    fn an_alias_with_pins_or_a_url_is_format_3_and_one_without_as_before() {
        let mut m = Manifest::new(pid(1), Unit::Mm, ProjectKind::Design);
        m.libraries.insert(
            Id::parse("passives", "a").unwrap(),
            Alias::local("../passives"),
        );
        let before = m.to_text();
        assert!(before.contains("\"format\": 1"), "{before}");
        assert!(
            before.contains(
                "\"libraries\": {\n    \"passives\": {\n      \"path\": \"../passives\"\n    }"
            ),
            "{before}"
        );
        let a = m
            .libraries
            .get_mut(&Id::parse("passives", "a").unwrap())
            .unwrap();
        a.labels
            .insert(Id::parse("r_4k7", "c").unwrap(), "B".into());
        a.project = Some(pid(2));
        let text = m.to_text();
        assert!(text.contains("\"format\": 3"), "{text}");
        assert_eq!(Manifest::read(text.as_bytes()).unwrap(), m);
        // Pinned to nothing: refused.
        let mut bad = m.clone();
        bad.libraries
            .get_mut(&Id::parse("passives", "a").unwrap())
            .unwrap()
            .labels
            .insert(Id::parse("c_1u", "c").unwrap(), " ".into());
        let e = Manifest::read(bad.to_text().as_bytes()).unwrap_err();
        assert_eq!(e.details["pointer"], "/libraries/passives/labels/c_1u");
    }

    #[test]
    fn a_url_alias_names_its_project() {
        let mut m = Manifest::new(pid(1), Unit::Mm, ProjectKind::Design);
        let mut a = Alias::local("lib");
        a.url = Some("file:///libs".into());
        m.libraries.insert(Id::parse("passives", "a").unwrap(), a);
        let e = Manifest::read(m.to_text().as_bytes()).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        assert_eq!(e.details["pointer"], "/libraries/passives/project");
        let a = m
            .libraries
            .get_mut(&Id::parse("passives", "a").unwrap())
            .unwrap();
        a.project = Some(pid(2));
        a.path = "../up".into();
        let e = Manifest::read(m.to_text().as_bytes()).unwrap_err();
        assert_eq!(e.details["pointer"], "/libraries/passives/path");
    }

    #[test]
    fn a_url_alias_has_no_working_library_and_is_no_fault() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        let mut m = Manifest::read(&std::fs::read(board.join(MANIFEST)).unwrap()).unwrap();
        let mut a = Alias::local("");
        a.url = Some("file:///libs".into());
        a.project = Some(pid(2));
        m.libraries.insert(Id::parse("passives", "a").unwrap(), a);
        write_atomic(&board.join(MANIFEST), m.to_text()).unwrap();
        let p = Project::load(&board).unwrap();
        assert_eq!(
            p.library("passives").unwrap_err().code,
            Code::LibraryForeignWorking
        );
        assert_eq!(p.faults(), []);
    }

    #[test]
    fn an_alias_naming_a_project_must_find_it() {
        let dir = tempfile::tempdir().unwrap();
        let (board, lib) = (dir.path().join("board"), dir.path().join("lib"));
        manifest(&lib, ProjectKind::Library, &[]);
        manifest(&board, ProjectKind::Design, &[("passives", "../lib")]);
        let mut m = Manifest::read(&std::fs::read(board.join(MANIFEST)).unwrap()).unwrap();
        let found = resolve(&board, &m);
        assert!(found[&Id::parse("passives", "a").unwrap()].is_ok());
        m.libraries
            .get_mut(&Id::parse("passives", "a").unwrap())
            .unwrap()
            .project = Some(pid(2));
        let e = resolve(&board, &m)
            .remove(&Id::parse("passives", "a").unwrap())
            .unwrap()
            .unwrap_err();
        assert_eq!(e.code, Code::DependencyProjectMismatch);
    }

    /// The test library's files written under `dir`.
    pub fn library_in(dir: &Path) {
        use crate::library::tests::{STEP, files};
        for (p, b) in files(STEP) {
            write_atomic(&dir.join(p), b).unwrap();
        }
    }

    #[test]
    fn a_fork_names_where_it_came_from_at_format_3() {
        let mut m = Manifest::new(pid(7), Unit::Mm, ProjectKind::Design);
        assert!(m.to_text().contains("\"format\": 1"));
        m.forked_from = Some(ForkedFrom {
            project: pid(6),
            commit: "a".repeat(40),
        });
        let text = m.to_text();
        assert!(text.contains("\"format\": 3"), "{text}");
        assert!(
            text.contains(&format!(
                "\"forked_from\": {{\n    \"commit\": \"{}\",\n    \"project\": \"{}\"",
                "a".repeat(40),
                "06".repeat(16)
            )),
            "{text}"
        );
        assert_eq!(Manifest::read(text.as_bytes()).unwrap(), m);
        // An older ryueda refuses it as too new rather than misreading it.
        let e = crate::doc::read::<serde_json::Value>(text.as_bytes(), MANIFEST, KIND, FORMAT_2)
            .unwrap_err();
        assert_eq!(e.code, crate::error::Code::FormatTooNew);
    }

    #[test]
    fn manifests_read_and_write_canonically() {
        let m = Manifest::new(pid(7), Unit::Mm, ProjectKind::Design);
        let text = m.to_text();
        assert_eq!(
            text,
            format!(
                "{{\n  \"default_unit\": \"mm\",\n  \"format\": 1,\n  \"kind\": \"ryueda.project\",\n  \"project\": \"{}\"\n}}\n",
                "07".repeat(16)
            )
        );
        assert_eq!(Manifest::read(text.as_bytes()).unwrap(), m);
        let lib = Manifest::new(pid(7), Unit::In, ProjectKind::Library).to_text();
        assert!(lib.contains("\"project_kind\": \"library\""));
        // Properties or a sheet other than the default are format 2.
        let mut two = m.clone();
        two.properties.insert("company".into(), "Seiraiyu".into());
        two.schematic.sheet.size = PaperSize::A4;
        let text2 = two.to_text();
        assert!(text2.contains("\"format\": 2") && text2.contains("\"size\": \"a4\""));
        assert_eq!(Manifest::read(text2.as_bytes()).unwrap(), two);
        assert_eq!(two.schematic.sheet.size_nm(), (297_000_000, 210_000_000));
        let mut bad_prop = two.clone();
        bad_prop.properties.insert("refdes".into(), "x".into());
        assert_eq!(
            Manifest::read(bad_prop.to_text().as_bytes())
                .unwrap_err()
                .code,
            Code::InvalidDocument
        );
        let bad = text.replace("\"project\": \"07", "\"project\": \"zz");
        assert_eq!(
            Manifest::read(bad.as_bytes()).unwrap_err().code,
            Code::InvalidDocument
        );
    }

    #[test]
    fn alias_paths_are_relative_folder_names() {
        for ok in ["../passives", "libs/passives", "../../a/b"] {
            assert!(path_ok(ok), "{ok}");
        }
        for bad in ["", "/abs", "a//b", "./a", "a/", "C:/x", "..\\x", "a/./b"] {
            assert!(!path_ok(bad), "{bad}");
        }
    }

    /// A repository holding a design project `board`, a library project
    /// `passives` beside it, and what else a test adds.
    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        manifest(&dir.path().join("passives"), ProjectKind::Library, &[]);
        library_in(&dir.path().join("passives"));
        dir
    }

    #[test]
    fn aliases_reach_library_projects_beside_the_project() {
        let dir = repo();
        let board = dir.path().join("board");
        let outside = tempfile::tempdir().unwrap();
        manifest(&outside.path().join("lib"), ProjectKind::Library, &[]);
        manifest(&dir.path().join("design"), ProjectKind::Design, &[]);
        manifest(
            &dir.path().join("nested"),
            ProjectKind::Library,
            &[("x", "../passives")],
        );
        let far = format!("../{}", "../".repeat(board.components().count() + 2));
        let far = format!(
            "{far}{}",
            outside
                .path()
                .join("lib")
                .to_string_lossy()
                .trim_start_matches('/')
        );
        manifest(
            &board,
            ProjectKind::Design,
            &[
                ("passives", "../passives"),
                ("none", "../none"),
                ("design", "../design"),
                ("nested", "../nested"),
                ("bad", "/abs"),
                ("far", &far),
            ],
        );
        let p = Project::load(&board).unwrap();
        let code = |a: &str| p.library(a).map(|_| ()).map_err(|e| e.code);
        assert_eq!(code("passives"), Ok(()));
        assert_eq!(code("self"), Ok(()));
        for a in ["none", "design", "bad", "far"] {
            assert_eq!(code(a), Err(Code::LibraryMissing), "{a}");
        }
        assert_eq!(code("nested"), Err(Code::LibraryNested));
        assert_eq!(code("other"), Err(Code::LibraryMissing));
        let lib = p.library("passives").unwrap();
        assert_eq!(lib.base, "../passives");
        assert!(lib.components.values().all(Loaded::is_sound));
        // Every fault, an alias's included, comes out once.
        assert_eq!(p.faults().len(), 5);
        let tracked: Vec<String> = Project::tracked(&board)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        assert!(
            tracked.contains(&"../passives/library/symbols/r.json".to_owned()),
            "{tracked:?}"
        );
        assert!(tracked.contains(&"../passives/ryueda.json".to_owned()));
        assert_eq!(tracked[0], MANIFEST);
    }

    #[test]
    fn components_resolve_across_libraries_one_step_only() {
        let dir = repo();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[("passives", "../passives")]);
        // The board's own component, on the alias's symbol and footprint.
        let c = r#"{"format": 1, "kind": "ryueda.libcomp", "prefix": "R", "symbol": {"library": "passives", "id": "r"},
            "footprints": [{"footprint": {"library": "passives", "id": "r_0402_1005metric"}}, {"footprint": {"id": "nothing"}}]}"#;
        write_atomic(&board.join("library/components/mine.json"), c).unwrap();
        // The library project's component naming a library of its own.
        let n = r#"{"format": 1, "kind": "ryueda.libcomp", "prefix": "R", "symbol": {"library": "other", "id": "r"}}"#;
        write_atomic(
            &dir.path().join("passives/library/components/nested.json"),
            n,
        )
        .unwrap();
        let p = Project::load(&board).unwrap();
        let mine = &p.library("self").unwrap().components[&Id::parse("mine", "c").unwrap()];
        let codes: Vec<(Code, &str)> = mine
            .faults
            .iter()
            .map(|f| (f.error.code, f.error.details["pointer"].as_str().unwrap()))
            .collect();
        assert_eq!(codes, [(Code::NotFound, "/footprints/1/footprint")]);
        assert_eq!(
            mine.faults[0].error.details["path"],
            "library/components/mine.json"
        );
        let nested = &p.library("passives").unwrap().components[&Id::parse("nested", "c").unwrap()];
        assert_eq!(nested.faults[0].error.code, Code::LibraryNested);
        assert_eq!(
            nested.faults[0].error.details["path"],
            "../passives/library/components/nested.json"
        );
    }

    /// `self` in a library project's file is that file's own library, as
    /// the library project reads it, never the library of a project that
    /// names it by an alias.
    #[test]
    fn self_in_an_aliased_library_is_its_own() {
        let dir = repo();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[("passives", "../passives")]);
        // The board's own library has a symbol `r` but no footprint, so
        // reaching it instead of the library project's would be `not_found`.
        let drawing = r#"{"format": 1, "kind": "ryueda.symbol", "name": "R"}"#;
        write_atomic(&board.join("library/symbols/r.json"), drawing).unwrap();
        let c = r#"{"format": 1, "kind": "ryueda.libcomp", "prefix": "R", "symbol": {"library": "self", "id": "r"},
            "footprints": [{"footprint": {"library": "self", "id": "r_0402_1005metric"}}]}"#;
        let path = dir.path().join("passives/library/components/explicit.json");
        write_atomic(&path, c).unwrap();
        let alone = Project::load(&dir.path().join("passives")).unwrap();
        let p = Project::load(&board).unwrap();
        let id = Id::parse("explicit", "c").unwrap();
        let faults = |p: &Project, alias: &str| {
            p.library(alias).unwrap().components[&id]
                .faults
                .iter()
                .map(|f| f.error.code)
                .collect::<Vec<_>>()
        };
        assert_eq!(faults(&alone, SELF), faults(&p, "passives"));
        assert!(
            !faults(&p, "passives").contains(&Code::NotFound),
            "{:?}",
            faults(&p, "passives")
        );
    }

    #[test]
    fn manifests_name_no_alias_self() {
        let mut m = Manifest::new(pid(7), Unit::Mm, ProjectKind::Design);
        m.libraries.insert(
            Id::parse(SELF, "alias").unwrap(),
            Alias::local("../passives"),
        );
        let e = Manifest::read(m.to_text().as_bytes()).unwrap_err();
        assert_eq!(
            (e.code, &e.details["pointer"]),
            (Code::InvalidDocument, &serde_json::json!("/libraries/self"))
        );
    }

    #[test]
    fn a_library_is_judged_by_its_own_standards_else_the_projects() {
        use crate::standards::Shapes;
        let dir = tempfile::tempdir().unwrap();
        let (board, passives) = (dir.path().join("board"), dir.path().join("passives"));
        manifest(&board, ProjectKind::Design, &[("passives", "../passives")]);
        manifest(&passives, ProjectKind::Library, &[]);
        let p = Project::load(&board).unwrap();
        assert_eq!(p.standards_for(SELF).unwrap().1, "built_in");
        assert_eq!(p.standards_for("passives").unwrap().1, "built_in");
        let iec = "{\"format\": 1, \"kind\": \"ryueda.standards\", \"shapes\": \"iec\"}\n";
        write_atomic(&board.join("library/standards.json"), iec).unwrap();
        let p = Project::load(&board).unwrap();
        let (s, from) = p.standards_for("passives").unwrap();
        assert_eq!((s.shapes, from.as_str()), (Shapes::Iec, SELF));
        let ansi = "{\"format\": 1, \"kind\": \"ryueda.standards\", \"shapes\": \"ansi\"}\n";
        write_atomic(&passives.join("library/standards.json"), ansi).unwrap();
        let p = Project::load(&board).unwrap();
        let (s, from) = p.standards_for("passives").unwrap();
        assert_eq!((s.shapes, from.as_str()), (Shapes::Ansi, "passives"));
        // A file that doesn't pass its checks judges nothing, and is a
        // fault of the project.
        write_atomic(
            &board.join("library/standards.json"),
            "{\"format\": 1, \"kind\": \"ryueda.standards\", \"grid_nm\": 0}\n",
        )
        .unwrap();
        let p = Project::load(&board).unwrap();
        assert_eq!(
            p.standards_for(SELF).unwrap_err().code,
            Code::StandardsInvalid
        );
        assert!(
            p.faults()
                .iter()
                .any(|f| f.error.code == Code::StandardsInvalid)
        );
    }

    /// The test library's files with a second component, `c_100n` (a copy
    /// of `r_100k`), each footprint named `name` when given.
    pub(crate) fn pinned_files(name: Option<&str>) -> BTreeMap<String, Vec<u8>> {
        let mut f = crate::library::tests::files(crate::library::tests::STEP);
        let r = f["library/components/r_100k.json"].clone();
        f.insert("library/components/c_100n.json".into(), r);
        if let Some(name) = name {
            for (p, b) in f.iter_mut() {
                if p.starts_with("library/footprints/") {
                    let mut v: serde_json::Value = serde_json::from_slice(b).unwrap();
                    v["name"] = name.into();
                    *b = crate::canonical::to_string(&v).into_bytes();
                }
            }
        }
        f
    }

    /// A pin as a resolver would read it from `files`.
    pub(crate) fn pinned_from(
        files: &BTreeMap<String, Vec<u8>>,
        c: &str,
        label: &str,
    ) -> std::sync::Arc<crate::pin::Pinned> {
        let id = |s: &str| Id::parse(s, "id").unwrap();
        let lib = crate::pin::from_files(files, &id("passives"), label, &id(c)).unwrap();
        std::sync::Arc::new(crate::pin::Pinned {
            alias: id("passives"),
            component: id(c),
            label: label.into(),
            project: pid(2),
            commit: "a".repeat(40),
            content: "c".repeat(64),
            obsolete: false,
            library: lib,
        })
    }

    /// A resolver over fixed pins of library `passives` (project 2), with
    /// the releases they come from.
    #[derive(Clone)]
    pub(crate) struct Fake {
        pub pins: BTreeMap<(String, String), std::sync::Arc<crate::pin::Pinned>>,
        pub releases: ryupdm::history::Releases,
    }

    impl Fake {
        pub(crate) fn new() -> Fake {
            Fake {
                pins: BTreeMap::new(),
                releases: ryupdm::history::Releases::default(),
            }
        }

        fn record(&mut self, c: &str, label: &str, kind: ryupdm::record::Kind) {
            let id = Id::parse(c, "id").unwrap();
            let n = self.releases.official.len();
            self.releases.official.insert(
                ryupdm::record::path(&id, label, kind),
                ryupdm::history::Official {
                    commit: format!("{:040x}", n + 1),
                    blob: gix::ObjectId::null(gix::hash::Kind::Sha1),
                    shallow: false,
                },
            );
        }

        /// `c` released at `label`, readable as a pin.
        pub(crate) fn release(&mut self, c: &str, label: &str) {
            self.record(c, label, ryupdm::record::Kind::Release);
            self.pins.insert(
                (c.into(), label.into()),
                pinned_from(&pinned_files(Some(&format!("at {label}"))), c, label),
            );
        }

        /// `c`'s `label` made obsolete.
        pub(crate) fn obsolete(&mut self, c: &str, label: &str) {
            self.record(c, label, ryupdm::record::Kind::Obsolete);
            if let Some(p) = self.pins.get_mut(&(c.into(), label.into())) {
                std::sync::Arc::make_mut(p).obsolete = true;
            }
        }
    }

    impl crate::pin::Resolve for Fake {
        fn pin(
            &self,
            _: &Path,
            alias: &Id,
            _: &Alias,
            c: &Id,
            label: &str,
            _: Option<&ryu_doc::lock::Lock>,
        ) -> Result<std::sync::Arc<crate::pin::Pinned>> {
            self.pins
                .get(&(c.to_string(), label.to_owned()))
                .cloned()
                .ok_or_else(|| Error::new(Code::LabelNotFound, format!("{alias}/{c}@{label}")))
        }

        fn releases_of(
            &self,
            _: &Path,
            _: &Alias,
        ) -> Result<(
            ryupdm::config::Config,
            std::sync::Arc<ryupdm::history::Releases>,
        )> {
            Ok((
                ryupdm::config::Config::default(),
                std::sync::Arc::new(self.releases.clone()),
            ))
        }

        fn file_at(&self, _: &Path, _: &Alias, _: &str, rel: &str) -> Result<Option<Vec<u8>>> {
            Ok(pinned_files(None).get(rel).cloned())
        }
    }

    /// The breakout (with its own library) in a design project whose
    /// manifest names library `passives` (project 2) at `../passives`,
    /// pinning `r_100k` at A and `c_100n` at B, and whose `r1` places
    /// `passives/r_100k`; and a resolver releasing `r_100k` at A and
    /// `c_100n` at A and B.
    pub(crate) fn pinned_board() -> (tempfile::TempDir, PathBuf, Fake) {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let mut m = Manifest::read(&std::fs::read(board.join(MANIFEST)).unwrap()).unwrap();
        let mut a = Alias::local("../passives");
        a.project = Some(pid(2));
        a.labels
            .insert(Id::parse("r_100k", "c").unwrap(), "A".into());
        a.labels
            .insert(Id::parse("c_100n", "c").unwrap(), "B".into());
        m.libraries.insert(Id::parse("passives", "a").unwrap(), a);
        write_atomic(&board.join(MANIFEST), m.to_text()).unwrap();
        let r1 = board.join("blocks/top/components/r1.json");
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&r1).unwrap()).unwrap();
        v["of"] = serde_json::json!({"library": "passives", "id": "r_100k"});
        write_atomic(&r1, crate::canonical::to_string(&v)).unwrap();
        let mut fake = Fake::new();
        fake.release("r_100k", "A");
        fake.release("c_100n", "A");
        fake.release("c_100n", "B");
        (dir, board, fake)
    }

    #[test]
    fn pinned_components_read_their_own_objects() {
        let mut fake = Fake::new();
        fake.release("r_100k", "A");
        fake.release("c_100n", "B");
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        let mut m = Manifest::read(&std::fs::read(board.join(MANIFEST)).unwrap()).unwrap();
        let mut a = Alias::local("../passives");
        a.project = Some(pid(2));
        a.labels
            .insert(Id::parse("r_100k", "c").unwrap(), "A".into());
        a.labels
            .insert(Id::parse("c_100n", "c").unwrap(), "B".into());
        m.libraries.insert(Id::parse("passives", "a").unwrap(), a);
        write_atomic(&board.join(MANIFEST), m.to_text()).unwrap();
        let aliases = resolve(&board, &m);
        let p =
            Project::load_from(&board, &crate::source::Folder(&board), &aliases, &fake).unwrap();
        let of = |c: &str| LibRef {
            library: Some(Id::parse("passives", "a").unwrap()),
            id: Id::parse(c, "c").unwrap(),
        };
        // Each sees its own footprint, though they share its ID.
        for (c, name) in [("r_100k", "at A"), ("c_100n", "at B")] {
            let lc = p.libcomp(SELF, &of(c)).unwrap();
            let fp = p
                .placed_footprint(&of(c), &lc.footprints[0].footprint)
                .unwrap();
            assert_eq!(fp.name, name);
            assert!(p.placed_symbol(&of(c), &lc.symbol).is_ok());
            assert_eq!(
                p.home(&of(c)).unwrap().base,
                format!("@passives/{}", &name[3..])
            );
        }
        // ../passives isn't there: the working library is missing, the
        // pins read regardless, and a pin that doesn't resolve says why.
        assert!(p.library("passives").is_err());
        let e = p.home(&of("c_1u")).unwrap_err();
        assert_eq!(e.code, Code::LibraryMissing);
        let mut m2 = m.clone();
        m2.libraries
            .get_mut(&Id::parse("passives", "a").unwrap())
            .unwrap()
            .labels
            .insert(Id::parse("c_1u", "c").unwrap(), "Z".into());
        write_atomic(&board.join(MANIFEST), m2.to_text()).unwrap();
        let p =
            Project::load_from(&board, &crate::source::Folder(&board), &aliases, &fake).unwrap();
        assert_eq!(p.home(&of("c_1u")).unwrap_err().code, Code::LabelNotFound);
    }

    /// Writes the test design's files (`design::tests::files`) in `dir`.
    pub fn design_in(dir: &Path) {
        for (p, b) in crate::design::tests::files() {
            write_atomic(&dir.join(p), b).unwrap();
        }
    }

    #[test]
    fn boards_are_tracked() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().join("board");
        manifest(&top, ProjectKind::Design, &[]);
        let b = top.join("boards/b/placements");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(top.join("boards/b/board.json"), "{}").unwrap();
        std::fs::write(b.join("r1.json"), "{}").unwrap();
        let t: Vec<String> = Project::tracked(&top).into_iter().map(|(p, _)| p).collect();
        assert!(t.contains(&"boards/b/board.json".to_owned()), "{t:?}");
        assert!(
            t.contains(&"boards/b/placements/r1.json".to_owned()),
            "{t:?}"
        );
    }

    #[test]
    fn a_project_preset_loads_and_a_board_may_name_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("board");
        manifest(&root, ProjectKind::Design, &[]);
        library_in(&root);
        design_in(&root);
        let mut doc = crate::board::preset::JLC_2L.document();
        doc["name"] = serde_json::json!("acme-2l");
        doc["clearance_nm"] = serde_json::json!(150_000);
        std::fs::create_dir_all(root.join("presets")).unwrap();
        std::fs::write(
            root.join("presets/acme-2l.json"),
            crate::canonical::to_string(&doc),
        )
        .unwrap();
        let p = Project::load(&root).unwrap();
        let id = Id::parse("acme-2l", "preset").unwrap();
        assert!(
            p.presets[&id].faults.is_empty(),
            "{:?}",
            p.presets[&id].faults
        );
        assert_eq!(
            crate::board::preset::resolve(&p, "acme-2l")
                .unwrap()
                .clearance_nm,
            150_000
        );
        // Its file is in the project's revision.
        doc["clearance_nm"] = serde_json::json!(160_000);
        std::fs::write(
            root.join("presets/acme-2l.json"),
            crate::canonical::to_string(&doc),
        )
        .unwrap();
        assert_ne!(Project::load(&root).unwrap().revision, p.revision);
        // A project preset can't take a built-in's name.
        doc["name"] = serde_json::json!("jlc-2l");
        std::fs::write(
            root.join("presets/jlc-2l.json"),
            crate::canonical::to_string(&doc),
        )
        .unwrap();
        let p = Project::load(&root).unwrap();
        assert!(
            p.faults()
                .iter()
                .any(|f| f.error.details["path"] == "presets/jlc-2l.json"
                    && f.error.code == Code::InvalidDocument),
            "{:?}",
            p.faults()
        );
    }

    #[test]
    fn a_board_rule_under_its_preset_is_a_fault() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().join("board");
        manifest(&top, ProjectKind::Design, &[]);
        library_in(&top);
        design_in(&top);
        let design = Project::load(&top)
            .unwrap()
            .conn
            .designs
            .keys()
            .next()
            .unwrap()
            .clone();
        let b = top.join("boards").join("b");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(
            b.join("board.json"),
            format!(r#"{{"design":"{design}","format":1,"kind":"ryueda.board","name":"B","outline":{{"edges":[{{"to":[10,0],"type":"line"}},{{"to":[10,10],"type":"line"}},{{"to":[0,10],"type":"line"}},{{"to":[0,0],"type":"line"}}],"start":[0,0]}},"preset":"jlc-2l"}}"#),
        )
        .unwrap();
        let before = Project::load(&top).unwrap();
        let rev = before.boards[&Id::parse("b", "board").unwrap()]
            .revision
            .clone();
        std::fs::write(
            b.join("rules.json"),
            r#"{"defaults":{"clearance_nm":1},"format":1,"kind":"ryueda.board-rules"}"#,
        )
        .unwrap();
        let p = Project::load(&top).unwrap();
        let faults = p.faults();
        assert!(
            faults.iter().any(|f| f.error.code == Code::RuleBelowPreset
                && f.error.details["path"] == "boards/b/rules.json"),
            "{faults:?}"
        );
        assert_ne!(p.boards[&Id::parse("b", "board").unwrap()].revision, rev);
    }

    #[test]
    fn an_unknown_preset_is_a_fault() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().join("board");
        manifest(&top, ProjectKind::Design, &[]);
        library_in(&top);
        design_in(&top);
        let design = Project::load(&top)
            .unwrap()
            .conn
            .designs
            .keys()
            .next()
            .unwrap()
            .clone();
        let b = top.join("boards").join("b");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(
            b.join("board.json"),
            format!(r#"{{"design":"{design}","format":1,"kind":"ryueda.board","name":"B","outline":{{"edges":[{{"to":[10,0],"type":"line"}},{{"to":[10,10],"type":"line"}},{{"to":[0,10],"type":"line"}},{{"to":[0,0],"type":"line"}}],"start":[0,0]}},"preset":"acme-6l"}}"#),
        )
        .unwrap();
        let p = Project::load(&top).unwrap();
        let faults = p.faults();
        let f: Vec<&Fault> = faults
            .iter()
            .filter(|f| f.error.code == Code::BoardPresetNotFound)
            .collect();
        assert_eq!(f.len(), 1, "{faults:?}");
        assert_eq!(f[0].error.details["pointer"], "/preset");
    }

    #[test]
    fn a_board_naming_no_design_is_a_fault() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().join("board");
        manifest(&top, ProjectKind::Design, &[]);
        library_in(&top);
        design_in(&top);
        let before = Project::load(&top).unwrap().revision;
        let b = top.join("boards").join("b");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(
            b.join("board.json"),
            r#"{"design":"nope","format":1,"kind":"ryueda.board","name":"B","outline":{"edges":[{"to":[10,0],"type":"line"},{"to":[10,10],"type":"line"},{"to":[0,10],"type":"line"},{"to":[0,0],"type":"line"}],"start":[0,0]},"preset":"jlc-2l"}"#,
        )
        .unwrap();
        let p = Project::load(&top).unwrap();
        let faults = p.faults();
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert_eq!(faults[0].error.code, Code::BoardDesignNotFound);
        assert_eq!(
            p.revision, before,
            "boards aren't in the project's revision"
        );
    }

    #[test]
    fn a_route_naming_no_net_of_its_design_is_a_fault() {
        let (dir, p) = crate::netlist::tests::project(&[]);
        let design = crate::netlist::one_design(&p, None).unwrap();
        let net = crate::board::occ::occurrences(&p, &design)
            .unwrap()
            .1
            .iter()
            .flat_map(|o| o.nets.values().cloned())
            .next()
            .unwrap();
        let root = &dir.path().join("board");
        let board = format!(
            r#"{{"design":"{design}","format":1,"kind":"ryueda.board","name":"B","outline":{{"edges":[{{"to":[10,0],"type":"line"}},{{"to":[10,10],"type":"line"}},{{"to":[0,10],"type":"line"}},{{"to":[0,0],"type":"line"}}],"start":[0,0]}},"preset":"jlc-2l"}}"#
        );
        std::fs::create_dir_all(root.join("boards/b/tracks")).unwrap();
        std::fs::write(root.join("boards/b/board.json"), board).unwrap();
        let track = |n: &str| {
            format!(
                r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{n}","points":[[0,0],[10,0]],"width_nm":5}}"#
            )
        };
        std::fs::write(root.join("boards/b/tracks/t1.json"), track(&net)).unwrap();
        let p = Project::load(root).unwrap();
        assert!(
            p.faults()
                .iter()
                .all(|f| f.error.code != Code::BoardNetNotFound),
            "{:?}",
            p.faults()
        );
        std::fs::write(root.join("boards/b/tracks/t1.json"), track("nope")).unwrap();
        let p = Project::load(root).unwrap();
        let f: Vec<_> = p
            .faults()
            .into_iter()
            .filter(|f| f.error.code == Code::BoardNetNotFound)
            .collect();
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].error.details["path"], "boards/b/tracks/t1.json");
        assert_eq!(f[0].error.details["pointer"], "/net");
    }

    #[test]
    fn a_project_reads_its_connectivity_against_its_library() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let p = Project::load(&board).unwrap();
        assert_eq!(p.faults(), []);
        assert_eq!(p.conn.blocks.len(), 2);
        let tracked: Vec<String> = Project::tracked(&board)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        for f in [
            "blocks/top/block.json",
            "blocks/top/components/r1.json",
            "blocks/top/instances/ch_a.json",
            "designs/d.json",
            "rails/gnd.json",
            "classes/power.json",
        ] {
            assert!(tracked.contains(&f.to_owned()), "{f}: {tracked:?}");
        }
        // A component's library component is this project's library's.
        let c =
            br#"{"format": 1, "kind": "ryueda.component", "of": {"id": "r_1k"}, "refdes": "R9"}"#;
        write_atomic(&board.join("blocks/top/components/r9.json"), c).unwrap();
        let q = Project::load(&board).unwrap();
        let faults = q.faults();
        let codes: Vec<(Code, &str)> = faults
            .iter()
            .map(|f| (f.error.code, f.error.details["path"].as_str().unwrap()))
            .collect();
        assert_eq!(codes, [(Code::NotFound, "blocks/top/components/r9.json")]);
        // The project's revision is its manifest's, erc.json's and the
        // top-level files'; a block's files are the block's.
        assert_eq!(q.revision, p.revision);
        assert_ne!(
            q.conn.blocks[&Id::parse("top", "b").unwrap()].revision,
            p.conn.blocks[&Id::parse("top", "b").unwrap()].revision
        );
        write_atomic(&board.join(ERC), "{}").unwrap();
        assert_ne!(Project::load(&board).unwrap().revision, p.revision);
    }

    #[test]
    fn a_library_project_holds_no_design() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("lib");
        manifest(&lib, ProjectKind::Library, &[]);
        library_in(&lib);
        design_in(&lib);
        let p = Project::load(&lib).unwrap();
        let faults = p.faults();
        let paths: Vec<&str> = faults
            .iter()
            .filter(|f| f.error.code == Code::InvalidDocument)
            .map(|f| f.error.details["path"].as_str().unwrap())
            .collect();
        assert_eq!(paths, ["designs", "blocks", "rails"]);
    }

    #[test]
    fn roots_are_found_above() {
        let dir = repo();
        let lib = dir.path().join("passives");
        assert_eq!(
            find_root(&lib.join("library/symbols")).unwrap(),
            plain(lib.canonicalize().unwrap())
        );
        assert_eq!(
            find_root(dir.path()).unwrap_err().code,
            Code::ProjectNotFound
        );
    }

    #[test]
    fn a_project_reads_its_style_and_its_organisations() {
        let d = tempfile::tempdir().unwrap();
        let org = d.path().join("org");
        std::fs::create_dir_all(&org).unwrap();
        tests::manifest(&org, ProjectKind::Library, &[]);
        std::fs::write(
            org.join(crate::style::FILE),
            r##"{"kind": "ryueda.style", "format": 1, "palette": {"brand": {"light": "#0055aa", "dark": "#66aaff"}}, "locks": ["colour"]}"##,
        )
        .unwrap();
        let me = d.path().join("me");
        std::fs::create_dir_all(&me).unwrap();
        tests::manifest(&me, ProjectKind::Design, &[("org", "../org")]);
        let mut m = Manifest::read(&std::fs::read(me.join(MANIFEST)).unwrap()).unwrap();
        m.schematic.style_from = Some(Id::parse("org", "alias").unwrap());
        std::fs::write(me.join(MANIFEST), m.to_text()).unwrap();
        std::fs::write(
            me.join(crate::style::FILE),
            r##"{"kind": "ryueda.style", "format": 1, "rules": [{"select": {"tag": "hv"}, "set": {"fill": "brand"}}]}"##,
        )
        .unwrap();
        let p = Project::load(&me).unwrap();
        let o = p.org_style.as_ref().expect("an organisation style");
        assert_eq!(o.alias, "org");
        assert_eq!(o.path, "../org/style.json");
        assert!(
            o.style
                .item
                .as_ref()
                .unwrap()
                .locks
                .contains(&"colour".to_owned())
        );
        assert_eq!(p.style.item.as_ref().unwrap().rules.len(), 1);
        assert!(p.faults().iter().all(|f| !f.is_error()), "{:?}", p.faults());
        // The project's style is in its revision.
        let before = p.revision.clone();
        std::fs::remove_file(me.join(crate::style::FILE)).unwrap();
        assert_ne!(Project::load(&me).unwrap().revision, before);
        // A style_from naming no alias is a fault.
        m.schematic.style_from = Some(Id::parse("nope", "alias").unwrap());
        std::fs::write(me.join(MANIFEST), m.to_text()).unwrap();
        assert!(
            Project::load(&me)
                .unwrap()
                .faults()
                .iter()
                .any(|f| f.error.code == Code::StyleInvalid)
        );
    }
}
