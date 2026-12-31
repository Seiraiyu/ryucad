//! Representations (design 734's Links): the ryucad and ryueda projects
//! items link to, found on disk by their manifests, and (Tasks 9 and 10)
//! the lines their BOMs give. ryuplm reads them through their files,
//! never their crates: ryucad's through ryupdm's structure reader
//! (feature `cad`), ryueda's through the `ryueda` executable.

use crate::error::{Code, Error, Result};
use crate::id::{Id, ProjectId};
use crate::source::Source;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The products an item may link to, and their manifests.
pub const PRODUCTS: [(&str, &str); 2] = [("ryucad", "ryucad.json"), ("ryueda", "ryueda.json")];

/// The manifest of `product`, `None` for a product links can't name.
pub fn manifest_of(product: &str) -> Option<&'static str> {
    PRODUCTS
        .iter()
        .find(|(p, _)| *p == product)
        .map(|(_, m)| *m)
}

/// The project ID the manifest `manifest` in `src` gives (its `project`),
/// `None` when it has none or doesn't read.
pub fn project_id(src: &dyn Source, manifest: &str) -> Option<ProjectId> {
    let bytes = src.read(manifest).ok()??;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    ProjectId::parse(v.get("project")?.as_str()?).ok()
}

/// Whether `part` is a part of the product's project `src` holds: a
/// ryucad part or assembly (`parts/<id>/part.json`), a ryueda design
/// (`designs/<id>.json`), library component
/// (`library/components/<id>.json`) or board (`boards/<id>/board.json`,
/// #1657).
pub fn part_exists(src: &dyn Source, product: &str, part: &Id) -> bool {
    let paths = match product {
        "ryucad" => vec![format!("parts/{part}/part.json")],
        "ryueda" => vec![
            format!("designs/{part}.json"),
            format!("library/components/{part}.json"),
            format!("boards/{part}/board.json"),
        ],
        _ => Vec::new(),
    };
    paths.iter().any(|p| matches!(src.read(p), Ok(Some(_))))
}

/// The `number` property the representation's properties file gives
/// (ryupdm's: `parts/<id>/properties.json` in ryucad,
/// `properties/<id>.json` in ryueda), `None` when it gives none.
pub fn number_of(src: &dyn Source, product: &str, part: &Id) -> Option<String> {
    let path = match product {
        "ryucad" => format!("parts/{part}/properties.json"),
        "ryueda" => format!("properties/{part}.json"),
        _ => return None,
    };
    let bytes = src.read(&path).ok()??;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let props = ryupdm::props::Properties::from_json_in(&v, product).ok()?;
    props.values.get("number")?.as_str().map(str::to_owned)
}

/// A ryucad component part's supplier and part number: its `component`
/// feature's `supplier` (ryucad 46.D), read from its file. `None` for any
/// other part.
pub fn component_of(src: &dyn Source, product: &str, part: &Id) -> Option<(String, String)> {
    if product != "ryucad" {
        return None;
    }
    let bytes = src
        .read(&format!("parts/{part}/features/component.json"))
        .ok()??;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    if v.get("type")?.as_str()? != "component" {
        return None;
    }
    let s = v.get("supplier")?;
    Some((
        s.get("name")?.as_str()?.to_owned(),
        s.get("mpn")?.as_str()?.to_owned(),
    ))
}

/// The representation projects found under some folders, by product and
/// project ID.
#[derive(Clone, Debug, Default)]
pub struct Index {
    found: BTreeMap<(String, ProjectId), PathBuf>,
    /// The folders scanned, in order.
    pub searched: Vec<PathBuf>,
}

impl Index {
    /// Every ryucad and ryueda project at or under `tops`, in order; a
    /// project ID found twice (two checkouts) keeps its first folder.
    pub fn scan(tops: &[PathBuf]) -> Index {
        Index::scan_with(tops, &Scans::default())
    }

    /// [`Index::scan`], each top's projects taken from `scans` when an
    /// earlier scan through it walked that top already: the same answer,
    /// in the same order.
    pub fn scan_with(tops: &[PathBuf], scans: &Scans) -> Index {
        let mut ix = Index::default();
        for t in tops {
            ix.searched.push(t.clone());
            for (product, pid, dir) in scans.of(t).iter() {
                ix.found
                    .entry((product.clone(), pid.clone()))
                    .or_insert_with(|| dir.clone());
            }
        }
        ix
    }

    /// Records `dir` as `product`'s project `project` (tests).
    pub fn insert(&mut self, product: &str, project: ProjectId, dir: PathBuf) {
        self.found.insert((product.to_owned(), project), dir);
    }

    /// The folder holding `product`'s project `project`.
    pub fn dir(&self, product: &str, project: &ProjectId) -> Option<&Path> {
        self.found
            .get(&(product.to_owned(), project.clone()))
            .map(PathBuf::as_path)
    }
}

/// Each top folder's representation projects, walked once and shared by
/// the scans that ask for it. `where-used` scans the same `--in` folders
/// once for its own catalogue and again for each other checkout; walking
/// them each time read every catalogue's item shards ten times over
/// (#1044).
#[derive(Default)]
pub struct Scans(std::sync::Mutex<BTreeMap<PathBuf, std::sync::Arc<Vec<Found>>>>);

/// A project found under a top: its product, project ID and folder.
type Found = (String, ProjectId, PathBuf);

impl Scans {
    /// The projects at or under `top`, by product in [`PRODUCTS`]'s order
    /// and then by folder, as [`Index::scan`] meets them.
    fn of(&self, top: &Path) -> std::sync::Arc<Vec<Found>> {
        let lock = || self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(f) = lock().get(top) {
            return f.clone();
        }
        let mut under = [Vec::new(), Vec::new()];
        projects_under(top, [true, true], &mut under);
        let mut found = Vec::new();
        for ((product, manifest), dirs) in PRODUCTS.iter().zip(under) {
            for dir in dirs {
                let dir = dir.canonicalize().unwrap_or(dir);
                if let Some(pid) = project_id(&crate::source::Folder(&dir), manifest) {
                    found.push(((*product).to_owned(), pid, dir));
                }
            }
        }
        lock()
            .entry(top.to_path_buf())
            .or_insert_with(|| std::sync::Arc::new(found))
            .clone()
    }

    /// How many tops have been walked.
    pub fn walked(&self) -> usize {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).len()
    }
}

/// `ryupdm::dependents::projects_under` for both [`PRODUCTS`] in one walk:
/// into `out[k]` the folders at or under `dir` holding product `k`'s
/// manifest, sorted, never looking inside one of that product's projects,
/// a hidden folder, `target` or `node_modules`. Also never inside a
/// catalogue's `items` and `documents` folders, which hold only ryuplm's
/// own files (anything else there is a load fault): a catalogue of
/// 10,000 items has a thousand shards (#1044).
fn projects_under(dir: &Path, active: [bool; 2], out: &mut [Vec<PathBuf>; 2]) {
    let mut active = active;
    for (k, (_, manifest)) in PRODUCTS.iter().enumerate() {
        if active[k] && dir.join(manifest).is_file() {
            out[k].push(dir.to_path_buf());
            active[k] = false;
        }
    }
    if !active.contains(&true) {
        return;
    }
    let catalogue = dir.join(crate::catalogue::MANIFEST).is_file();
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.')
                && !ryupdm::dependents::SKIPPED.contains(&name.as_ref())
                && !(catalogue && (name == crate::ids::ITEMS || name == crate::ids::DOCUMENTS))
        })
        .map(|e| e.path())
        .collect();
    entries.sort();
    for d in entries {
        projects_under(&d, active, out);
    }
}

/// Where representations are looked for: the catalogue's Git work tree
/// (its own folder outside one), then `folders`.
pub fn tops(here: &Path, folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    match ryu_git::discover_upwards(here, false).and_then(|r| r.workdir().map(Path::to_path_buf)) {
        Some(w) => out.push(w.canonicalize().unwrap_or(w)),
        None => out.push(here.to_path_buf()),
    }
    for f in folders {
        if !out.contains(f) {
            out.push(f.clone());
        }
    }
    out
}

/// One line a representation's BOM gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepLine {
    /// What tells it from the representation's other lines: ryupdm's row
    /// key for ryucad (`<part>` or `<project>:<part>`), ryueda's part,
    /// value and footprint joined by NUL.
    pub key: String,
    /// The child representation's project: `None` when ryueda names it by
    /// a library alias with no project ID, so no item can link it.
    pub project: Option<ProjectId>,
    pub part: Id,
    /// How many: ryucad's instance count, ryueda's populated occurrences.
    pub quantity: u64,
    /// ryucad's item number in the assembly.
    pub find: Option<String>,
    /// ryueda's designators.
    pub refdes: Option<String>,
}

/// What reading a representation lost, or couldn't judge (#2550).
#[derive(Clone, Debug, PartialEq)]
pub struct Unread {
    /// The file it is about, in the representation's project.
    pub path: String,
    pub what: Lost,
    /// The reader's error.
    pub cause: Error,
}

/// What an [`Unread`] means for the lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lost {
    /// The file can't be read: what it places is missing.
    File,
    /// This pattern reads, but what it follows or copies doesn't, or isn't
    /// there: its copies are missing until the files are mended.
    Copies(Id),
    /// This pattern's files read, but its copies can't be counted here.
    /// Missing, by a number nobody knows here.
    Uncounted(Id, Uncounted),
    /// This placed part is a line all the same: only its own file doesn't
    /// read.
    Listed(Id),
}

/// Why a pattern's copies can't be counted here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Uncounted {
    /// It follows this fill, `<instance>/<feature>`. ryucad can't follow
    /// one either (`fill_not_followed`): the assembly doesn't build.
    Fill(String),
    /// It follows `on`, in a part placed at release `label`, of this
    /// project or (`elsewhere`) another: ryuplm looks up neither.
    Release {
        on: String,
        label: String,
        elsewhere: bool,
    },
}

impl Uncounted {
    /// Why, and what to do about it, for assembly `part` read at `rev`.
    /// Every command named is run by `tests/advice.rs`: `ryucad bom`
    /// counts the copies or says it can't, where `ryucad inspect` leaves
    /// out a pattern that doesn't build without a word (#2578).
    fn says(&self, part: &Id, rev: &str) -> String {
        let at = match rev {
            "working" => String::new(),
            commit => format!(" --rev {commit}"),
        };
        match self {
            Uncounted::Fill(on) => format!(
                "it follows the fill pattern {on}, which ryucad can't do, so the assembly doesn't build in ryucad (`ryucad rebuild {part}{at}` in its project says so); make it follow a linear pattern instead"
            ),
            Uncounted::Release {
                on,
                label,
                elsewhere: false,
            } => format!(
                "it follows {on} at release {label}, and ryuplm doesn't look up releases here; `ryucad bom {part}{at}` in its project counts them"
            ),
            Uncounted::Release {
                on,
                label,
                elsewhere: true,
            } => format!(
                "it follows {on} at release {label} of another project, and ryuplm doesn't look up releases here; `ryucad bom {part}{at}` in its project counts them, once `ryucad deps fetch` there has fetched the other project"
            ),
        }
    }
}

impl Unread {
    /// Its fault on item `id`, whose link it was read through:
    /// `bom_unread`, an error when the lines are short, a warning when the
    /// part is listed; `bom_uncounted`, a warning, for copies nobody can
    /// count here.
    pub fn fault(&self, id: &Id, link: &crate::item::Link, rev: &str) -> crate::fault::Fault {
        use crate::fault::{Fault, Severity};
        let d = &self.cause.details;
        let why = match (d["format"].as_u64(), d["supported"].as_u64()) {
            // The reader's message names the program its format is of.
            (Some(f), Some(s)) if self.cause.code == Code::FormatTooNew => {
                let reader = match link.product.as_str() {
                    "ryucad" => "ryuplm",
                    other => other,
                };
                format!("it has format {f}, and this {reader} reads up to {s}; upgrade {reader}")
            }
            _ => self.cause.message.clone(),
        };
        let of = format!("item {id}: {} {}", link.product, link.part);
        let path = &self.path;
        let (code, severity, message) = match &self.what {
            Lost::File => (
                Code::BomUnread,
                Severity::Error,
                format!(
                    "{of}: {path} can't be read, so what it places is missing from the BOM: {why}"
                ),
            ),
            Lost::Copies(p) => (
                Code::BomUnread,
                Severity::Error,
                format!(
                    "{of}: the copies pattern {p} places are missing from the BOM, because of {path}: {why}"
                ),
            ),
            Lost::Uncounted(p, u) => (
                Code::BomUncounted,
                Severity::Warning,
                format!(
                    "{of}: how many copies pattern {p} places is unknown, not zero, and they are missing from the BOM: {}",
                    u.says(&link.part, rev)
                ),
            ),
            Lost::Listed(c) => (
                Code::BomUnread,
                Severity::Warning,
                format!("{of}: places {c}, whose {path} can't be read; its line is counted: {why}"),
            ),
        };
        let mut e = Error::new(code, message)
            .with("item", id)
            .with("product", &link.product)
            .with("project", &link.project)
            .with("part", &link.part)
            .with("path", path)
            .with("rev", rev)
            .with("cause", &self.cause);
        // `supported` only beside a newer format: a reader tells a file
        // newer than its program from a broken one by it.
        let keys: &[&str] = match self.cause.code {
            Code::FormatTooNew => &["format", "supported", "feature"],
            _ => &["feature"],
        };
        for &k in keys {
            if let Some(v) = d.get(k) {
                e = e.with(k, v);
            }
        }
        if let Lost::Listed(c) = &self.what {
            e = e.with("child", c);
        }
        Fault::of(severity, e)
    }
}

/// The lines one representation gave, and the revision they were read
/// at: `working`, or a commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub lines: Vec<RepLine>,
    /// What couldn't be read, never dropped without a word (#2550).
    pub unread: Vec<Unread>,
    pub rev: String,
    /// What it is ([`Shape`]).
    pub shape: Shape,
}

/// What a representation is, besides its lines (ryuplm 10.A): a ryucad
/// assembly a PCBA import made, naming the ryueda project its document
/// came from when that reads (#1659); a ryueda design; anything else.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Plain,
    Pcba {
        project: Option<ProjectId>,
    },
    Design,
}

/// Which revision of the catalogue lines are read for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum At {
    Working,
    /// A commit of the catalogue's repository, in hex.
    Commit(String),
}

impl At {
    pub fn text(&self) -> &str {
        match self {
            At::Working => "working",
            At::Commit(c) => c,
        }
    }
}

/// Where representation lines come from.
pub trait Reps {
    fn lines(&mut self, link: &crate::item::Link, at: &At) -> Result<Read>;
}

/// `item_link_unresolved` for `link`, saying why.
pub fn unresolved(link: &crate::item::Link, why: &str) -> Error {
    Error::new(
        Code::ItemLinkUnresolved,
        format!(
            "{} {}:{} can't be read: {why}",
            link.product, link.project, link.part
        ),
    )
    .with("product", &link.product)
    .with("project", &link.project)
    .with("part", &link.part)
}

/// Representation lines held in memory, by what a link names, and each
/// one's shape when it isn't [`Shape::Plain`], and what of it can't be
/// read: for tests, the golden and fuzzing.
#[derive(Clone, Debug, Default)]
pub struct Fixed(
    pub BTreeMap<(String, ProjectId, Id), Vec<RepLine>>,
    pub BTreeMap<(String, ProjectId, Id), Shape>,
    pub BTreeMap<(String, ProjectId, Id), Vec<Unread>>,
);

impl Reps for Fixed {
    fn lines(&mut self, link: &crate::item::Link, at: &At) -> Result<Read> {
        let k = (
            link.product.clone(),
            link.project.clone(),
            link.part.clone(),
        );
        let lines = self
            .0
            .get(&k)
            .cloned()
            .ok_or_else(|| unresolved(link, "it isn't held"))?;
        Ok(Read {
            lines,
            unread: self.2.get(&k).cloned().unwrap_or_default(),
            rev: at.text().to_owned(),
            shape: self.1.get(&k).cloned().unwrap_or_default(),
        })
    }
}

/// The variable naming the `ryueda` executable; `ryueda` on PATH without it.
pub const RYUEDA_EXE: &str = "RYUEDA_EXE";

/// The lines of `ryueda bom`'s answer (`schema` 1) for a design of the
/// project `own`: `self/<id>` lines are `own`'s components,
/// `<project>:<id>` another project's, `<alias>/<id>` of no known
/// project. A line of `kind` `board` (`board/<id>`) is the design's own
/// project's bare board (#1657). A line whose every occurrence is DNP (quantity 0) buys
/// nothing and is left out. The answer's `problems` are the files ryueda
/// couldn't read (#2550). Anything else is `item_link_unresolved`.
pub fn eda_answer(stdout: &[u8], own: &ProjectId) -> Result<(Vec<RepLine>, Vec<Unread>)> {
    let bad = |why: String| {
        Error::new(
            Code::ItemLinkUnresolved,
            format!("ryueda's bom answer {why}"),
        )
    };
    let v: Value = serde_json::from_slice(stdout).map_err(|e| bad(format!("isn't JSON: {e}")))?;
    if v.get("ok") != Some(&Value::Bool(true)) {
        let msg = v
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("is a failure");
        return Err(bad(format!("is an error: {msg}"))
            .with("ryueda", v.get("error").cloned().unwrap_or(Value::Null)));
    }
    let r = &v["result"];
    if r.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err(bad(
            "isn't schema 1: upgrade ryuplm or ryueda so they agree".to_owned(),
        ));
    }
    let list = r
        .get("lines")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("has no lines".to_owned()))?;
    let mut out = Vec::new();
    for (i, l) in list.iter().enumerate() {
        let text = |k: &str| l.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let part_text = text("part");
        let quantity = l
            .get("quantity")
            .and_then(Value::as_u64)
            .ok_or_else(|| bad(format!("line {i} has no quantity")))?;
        if quantity == 0 {
            continue;
        }
        let kind = l.get("kind").and_then(Value::as_str);
        let (project, id) = if kind == Some("board") {
            // The design's own board, whatever an alias named `board`
            // would say (#1657).
            let id = part_text
                .strip_prefix("board/")
                .ok_or_else(|| bad(format!("line {i} is a board but names {part_text:?}")))?;
            (Some(own.clone()), id)
        } else if let Some(id) = part_text.strip_prefix("self/") {
            (Some(own.clone()), id)
        } else if let Some((p, id)) = part_text.split_once(':') {
            let p =
                ProjectId::parse(p).map_err(|_| bad(format!("line {i} names project {p:?}")))?;
            (Some(p), id)
        } else if let Some((_, id)) = part_text.split_once('/') {
            (None, id)
        } else {
            return Err(bad(format!("line {i} names part {part_text:?}")));
        };
        let part =
            Id::parse(id, "part").map_err(|_| bad(format!("line {i} names part {part_text:?}")))?;
        out.push(RepLine {
            key: format!("{part_text}\0{}\0{}", text("value"), text("footprint")),
            project,
            part,
            quantity,
            find: None,
            refdes: Some(text("refdes")).filter(|s| !s.is_empty()),
        });
    }
    let mut unread = Vec::new();
    for p in r
        .get("problems")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        // A newer ryueda's code this ryuplm doesn't know is still said.
        let cause = serde_json::from_value(p.clone()).unwrap_or_else(|_| {
            let message = p.get("message").and_then(Value::as_str);
            let mut e = Error::new(Code::Internal, message.unwrap_or("ryueda gave no reason"));
            e.details = p.get("details").cloned().unwrap_or(Value::Null);
            e.with("code", p.get("code"))
        });
        let path = cause.details["path"].as_str().unwrap_or("a file");
        unread.push(Unread {
            path: path.to_owned(),
            what: Lost::File,
            cause,
        });
    }
    Ok((out, unread))
}

/// The executable [`RYUEDA_EXE`] names, else `ryueda` on PATH.
pub fn ryueda_exe() -> PathBuf {
    std::env::var_os(RYUEDA_EXE)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("ryueda"))
}

/// `exe -C <dir> --no-daemon bom <part> [--rev <rev>]`, read by
/// [`eda_answer`].
pub fn eda_lines_with(
    exe: &Path,
    dir: &Path,
    own: &ProjectId,
    part: &Id,
    rev: Option<&str>,
) -> Result<(Vec<RepLine>, Vec<Unread>)> {
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("-C")
        .arg(dir)
        .arg("--no-daemon")
        .arg("bom")
        .arg(part.as_str());
    if let Some(r) = rev {
        cmd.arg("--rev").arg(r);
    }
    let out = cmd
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| {
            Error::new(
                Code::ItemLinkUnresolved,
                format!(
                    "{} couldn't be run ({e}): install ryueda, or set {RYUEDA_EXE} to it",
                    exe.display()
                ),
            )
            .with("exe", exe.display().to_string())
        })?;
    eda_answer(&out.stdout, own)
}

/// The direct children of ryucad's `part` (in `src`, already loaded as
/// `project`) as lines: ryupdm's indented BOM one level deep, each row its
/// part, project (`own` for the project's own parts), instance count and
/// item number. A plain part has none. `cache` is the structure reader's,
/// kept by the caller across the parts of one project (#1656). With them,
/// what couldn't be read (#2550): the tree's own problems (a placement or
/// a pattern), the part's own file, and the files of placed parts at
/// `working`, whose lines stand. A part placed at a release label isn't
/// resolved here (no history is given), so its files aren't judged.
#[cfg(feature = "cad")]
pub fn cad_lines(
    src: &dyn Source,
    project: &ryucad_doc::doc::project::Project,
    cache: &mut ryupdm::structure::Cache,
    own: &ProjectId,
    part: &Id,
) -> Result<(Vec<RepLine>, Vec<Unread>)> {
    use ryucad_doc::doc::assembly::Rev;
    let mut reader = ryupdm::structure::Reader::new(src, project, None, None, cache);
    let tree = ryupdm::bom::tree(&mut reader, part, &Rev::Working, Some(1))?;
    let unread = |e: &Error, fallback: String, what: Lost| Unread {
        path: e.details["path"].as_str().map_or(fallback, str::to_owned),
        what,
        cause: e.clone(),
    };
    let mut lost = Vec::new();
    // What kind of part it is isn't known, so neither is what it places.
    if let Ok(n) = &tree.node
        && let Err(e) = &n.part.file
    {
        lost.push(unread(e, format!("parts/{part}/part.json"), Lost::File));
    }
    for e in &tree.problems {
        let feature = e.details["feature"].as_str().unwrap_or_default();
        let at = format!("parts/{part}/features/{feature}.json");
        let mut u = unread(e, at, lost_by(project, part, feature, e));
        // The reader was given no releases, so its "isn't official yet"
        // was never checked (#2562); and no rebuild knows a fill's copies.
        match &u.what {
            Lost::Uncounted(_, Uncounted::Release { on, label, .. }) => {
                u.cause.message = format!("{on} is at release {label}, which isn't looked up here");
            }
            Lost::Uncounted(_, Uncounted::Fill(on)) => {
                u.cause.message = format!("{on} is a fill, whose copies can't be followed");
            }
            _ => {}
        }
        lost.push(u);
    }
    for c in tree.children.iter().filter(|c| c.rev == Rev::Working) {
        let (e, file) = match &c.node {
            Err(e) => (e, "part.json"),
            Ok(n) => match (&n.part.file, &n.properties) {
                (Err(e), _) => (e, "part.json"),
                // Whether it is a reference part, in no BOM, isn't known.
                (_, Err(e)) => (e, "properties.json"),
                _ => continue,
            },
        };
        let at = format!("parts/{}/{file}", c.part);
        lost.push(unread(e, at, Lost::Listed(c.part.clone())));
    }
    let lines = tree
        .children
        .iter()
        .map(|c| RepLine {
            key: c.key().to_string(),
            project: Some(c.project().cloned().unwrap_or_else(|| own.clone())),
            part: c.part.clone(),
            quantity: c.count,
            find: c.item.map(|n| n.to_string()),
            refdes: None,
        })
        .collect();
    Ok((lines, lost))
}

/// What the structure reader's problem `e` with `feature` of `part` lost:
/// the feature's own file, or the copies of a pattern that reads.
#[cfg(feature = "cad")]
fn lost_by(
    project: &ryucad_doc::doc::project::Project,
    part: &Id,
    feature: &str,
    e: &Error,
) -> Lost {
    use ryucad_doc::doc::assembly::Rev;
    use ryucad_doc::doc::files::Feature;
    use ryucad_doc::doc::pattern::Kind;
    let (Ok(p), Ok(fid)) = (project.part(part), Id::parse(feature, "feature")) else {
        return Lost::File;
    };
    let Some(Ok(Feature::InstancePattern(pattern))) = p.features.get(&fid) else {
        return Lost::File;
    };
    // What it follows, through parts of this project as far as the first
    // at a release label, which the reader couldn't resolve.
    let uncounted = || {
        let driver = pattern.form.driver()?;
        let on = driver
            .instance
            .iter()
            .chain([&driver.feature])
            .map(Id::as_str)
            .collect::<Vec<_>>()
            .join("/");
        let mut at = p;
        for step in &driver.instance {
            let Some(Ok(Feature::Instance(i))) = at.features.get(step) else {
                return None;
            };
            let released = |label: &String, elsewhere| {
                Some(Uncounted::Release {
                    on: on.clone(),
                    label: label.clone(),
                    elsewhere,
                })
            };
            match (&i.rev, e.code) {
                (Rev::Working, _) => at = project.part(&i.part).ok()?,
                (Rev::Label(l), Code::LabelNotOfficial) => return released(l, false),
                (Rev::Foreign { label, .. }, Code::DependencyNotFetched) => {
                    return released(label, true);
                }
                // Its own fault: no such release, a record that doesn't
                // read, or what its files hold.
                _ => return None,
            }
        }
        match at.features.get(&driver.feature) {
            Some(Ok(Feature::Pattern(x)))
                if e.code == Code::NotFound && matches!(x.kind, Kind::Fill { .. }) =>
            {
                Some(Uncounted::Fill(on))
            }
            _ => None,
        }
    };
    match uncounted() {
        Some(u) => Lost::Uncounted(fid, u),
        None => Lost::Copies(fid),
    }
}

/// The PCBA document a ryucad part's instances place occurrences of,
/// when a PCBA import made it (an instance carries `pcba`, feature format
/// 28): the first such instance's, in feature ID order (`Part::features`
/// is a `BTreeMap`).
#[cfg(feature = "cad")]
fn pcba_file(project: &ryucad_doc::doc::project::Project, part: &Id) -> Option<String> {
    use ryucad_doc::doc::files::Feature;
    let p = project.part(part).ok()?;
    p.features.values().find_map(|f| match f {
        Ok(Feature::Instance(i)) => i.pcba.as_ref().map(|u| u.file.clone()),
        _ => None,
    })
}

/// A ryucad project read once for a run (#1656): its files at a commit
/// (`None`: the working files, read from its folder), the project loaded
/// from them, and the structure reader's cache.
#[cfg(feature = "cad")]
struct Loaded {
    files: Option<BTreeMap<String, Vec<u8>>>,
    project: ryucad_doc::doc::project::Project,
    cache: ryupdm::structure::Cache,
}

/// The commit `rev` names in `repo`, in hex (ryupdm's own rule).
pub fn commit_hex(repo: &gix::Repository, rev: &str) -> Result<String> {
    let id = repo.rev_parse_single(rev).map_err(|e| {
        Error::new(Code::RevNotFound, format!("no revision {rev}: {e}")).with("rev", rev)
    })?;
    Ok(id
        .object()
        .map_err(ryupdm::history::git_error)?
        .peel_to_commit()
        .map_err(ryupdm::history::git_error)?
        .id
        .to_string())
}

/// A representation's lines, what of it couldn't be read, and its shape.
type Parts = (Vec<RepLine>, Vec<Unread>, Shape);

/// Representation lines read from disk: projects found by an [`Index`],
/// ryucad's in process, ryueda's through its executable, each link and
/// revision read once.
pub struct Disk {
    pub index: Index,
    /// The catalogue's repository and work tree: a representation inside
    /// it is read at the catalogue's commit (ryucad's, behind `cad`;
    /// ryueda's through `--rev`).
    repo: Option<gix::Repository>,
    workdir: Option<PathBuf>,
    memo: BTreeMap<(String, ProjectId, Id, At), std::result::Result<Read, Error>>,
    /// ryucad projects loaded for this run, by folder and commit (`None`
    /// for the working files): each once, however many links name it
    /// (#1656: a deep BOM loaded the project once per linked part).
    #[cfg(feature = "cad")]
    projects: BTreeMap<(PathBuf, Option<String>), std::result::Result<Loaded, Error>>,
    /// How many ryucad projects this reader loaded: what the tests count.
    #[cfg(all(test, feature = "cad"))]
    loads: usize,
}

impl Disk {
    /// A reader over `index` for the catalogue at `here`.
    pub fn new(index: Index, here: &Path) -> Disk {
        let repo = ryu_git::discover_upwards(here, false);
        let workdir = repo
            .as_ref()
            .and_then(|r| r.workdir().map(Path::to_path_buf))
            .map(|w| w.canonicalize().unwrap_or(w));
        Disk {
            index,
            repo,
            workdir,
            memo: BTreeMap::new(),
            #[cfg(feature = "cad")]
            projects: BTreeMap::new(),
            #[cfg(all(test, feature = "cad"))]
            loads: 0,
        }
    }

    /// `dir`'s place in the catalogue's repository (`/`-separated, ending
    /// in `/` unless the root), when it lies in its work tree.
    fn prefix(&self, dir: &Path) -> Option<String> {
        let rel = dir.strip_prefix(self.workdir.as_ref()?).ok()?;
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        Some(if parts.is_empty() {
            String::new()
        } else {
            format!("{}/", parts.join("/"))
        })
    }

    fn read(&mut self, link: &crate::item::Link, at: &At) -> Result<Read> {
        let dir = self
            .index
            .dir(&link.product, &link.project)
            .ok_or_else(|| {
                unresolved(link, "no folder searched holds the project")
                    .with("searched", &self.index.searched)
            })?
            .to_path_buf();
        // Decision 3: at the catalogue's commit inside its work tree, else
        // the working files, and the lines say which.
        let commit = match at {
            At::Commit(c) if self.prefix(&dir).is_some() => Some(c.clone()),
            _ => None,
        };
        // Whatever a product's reader refuses with (its own not-found, a
        // file that doesn't read, ryueda's answer) is this link's
        // `item_link_unresolved`, the reader's error kept as its cause.
        let (lines, unread, shape) = self
            .product_lines(&dir, link, commit.as_deref())
            .map_err(|e| unresolved(link, &e.message).with("cause", &e))?;
        Ok(Read {
            lines,
            unread,
            rev: commit.unwrap_or_else(|| "working".to_owned()),
            shape,
        })
    }

    /// The lines of `link`'s representation in `dir`, what of it couldn't be
    /// read, and its shape, at `commit` when
    /// given (the catalogue's commit, the representation being in its work
    /// tree), else its working files.
    fn product_lines(
        &mut self,
        dir: &Path,
        link: &crate::item::Link,
        commit: Option<&str>,
    ) -> Result<Parts> {
        match link.product.as_str() {
            "ryueda" => {
                // Only a design has a BOM; a library component is a leaf.
                // Looked for at the revision read, so a design added or
                // deleted since is judged as it was.
                let design = format!("designs/{}.json", link.part);
                let there = match (commit, &self.repo) {
                    (Some(c), Some(repo)) => {
                        let prefix = self.prefix(dir).unwrap_or_default();
                        ryupdm::history::file_at(repo, c, &prefix, &design)?.is_some()
                    }
                    _ => crate::source::Folder(dir).read(&design)?.is_some(),
                };
                if there {
                    let (lines, unread) =
                        eda_lines_with(&ryueda_exe(), dir, &link.project, &link.part, commit)?;
                    Ok((lines, unread, Shape::Design))
                } else {
                    Ok((Vec::new(), Vec::new(), Shape::Plain))
                }
            }
            "ryucad" => self.cad(dir, link, commit),
            other => Err(Error::new(
                Code::InvalidParam,
                format!("{other} isn't a product links read"),
            )),
        }
    }

    #[cfg(feature = "cad")]
    fn cad(&mut self, dir: &Path, link: &crate::item::Link, commit: Option<&str>) -> Result<Parts> {
        let key = (dir.to_path_buf(), commit.map(str::to_owned));
        if !self.projects.contains_key(&key) {
            let loaded = self.load(dir, commit);
            #[cfg(test)]
            {
                self.loads += 1;
            }
            self.projects.insert(key.clone(), loaded);
        }
        let (lines, unread, pcba) = {
            let loaded = match self.projects.get_mut(&key) {
                Some(Ok(l)) => l,
                Some(Err(e)) => return Err(e.clone()),
                None => unreachable!("loaded above"),
            };
            let folder = crate::source::Folder(dir);
            let src: &dyn Source = match &loaded.files {
                Some(files) => files,
                None => &folder,
            };
            let (lines, unread) = cad_lines(
                src,
                &loaded.project,
                &mut loaded.cache,
                &link.project,
                &link.part,
            )?;
            (lines, unread, pcba_file(&loaded.project, &link.part))
        };
        let shape = match pcba {
            Some(path) => Shape::Pcba {
                project: self.pcba_source(dir, commit, &path),
            },
            None => Shape::Plain,
        };
        Ok((lines, unread, shape))
    }

    /// The ryueda project the PCBA document at `path` came from (its
    /// `source.project`), read at `commit` when given, else from the
    /// working files: `None` when it doesn't read.
    #[cfg(feature = "cad")]
    fn pcba_source(&self, dir: &Path, commit: Option<&str>, path: &str) -> Option<ProjectId> {
        let bytes = match (commit, &self.repo) {
            (Some(c), Some(repo)) => {
                let prefix = self.prefix(dir).unwrap_or_default();
                ryupdm::history::file_at(repo, c, &prefix, path).ok()??
            }
            _ => crate::source::Folder(dir).read(path).ok()??,
        };
        let v: Value = serde_json::from_slice(&bytes).ok()?;
        ProjectId::parse(v.pointer("/source/project")?.as_str()?).ok()
    }

    /// The ryucad project in `dir`, at `commit` when given (inside the
    /// catalogue's work tree), else its working files.
    #[cfg(feature = "cad")]
    fn load(&self, dir: &Path, commit: Option<&str>) -> Result<Loaded> {
        use ryucad_doc::doc::project::Project;
        match (commit, &self.repo) {
            (Some(c), Some(repo)) => {
                let prefix = self.prefix(dir).unwrap_or_default();
                let files = ryupdm::history::files_for::<ryupdm::cad::Cad>(repo, c, &prefix)?;
                let project = Project::load_from(Path::new(""), &files)?;
                Ok(Loaded {
                    files: Some(files),
                    project,
                    cache: ryupdm::structure::Cache::new(),
                })
            }
            _ => Ok(Loaded {
                files: None,
                project: Project::load_from(dir, &crate::source::Folder(dir))?,
                cache: ryupdm::structure::Cache::new(),
            }),
        }
    }

    #[cfg(not(feature = "cad"))]
    fn cad(
        &mut self,
        _dir: &Path,
        _link: &crate::item::Link,
        _commit: Option<&str>,
    ) -> Result<Parts> {
        Err(Error::new(
            Code::ItemLinkUnresolved,
            "this ryuplm was built without ryucad's reader (feature cad)",
        ))
    }
}

impl Reps for Disk {
    fn lines(&mut self, link: &crate::item::Link, at: &At) -> Result<Read> {
        let key = (
            link.product.clone(),
            link.project.clone(),
            link.part.clone(),
            at.clone(),
        );
        if let Some(r) = self.memo.get(&key) {
            return r.clone();
        }
        let r = self.read(link, at);
        self.memo.insert(key, r.clone());
        r
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    pub(crate) fn pid(n: u8) -> ProjectId {
        ProjectId::from_bytes([n; 16])
    }

    /// A ryucad project at `dir` with ID `project`: `parts` as plain
    /// boxes, `assemblies` placing `(part, count)` instances.
    pub(crate) fn cad_project(
        dir: &Path,
        project: &ProjectId,
        parts: &[&str],
        assemblies: &[(&str, &[(&str, usize)])],
    ) {
        let put = |rel: &str, v: serde_json::Value| {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, crate::canonical::to_string(&v)).unwrap();
        };
        put(
            "ryucad.json",
            serde_json::json!({"default_unit": "mm", "format": 2, "kind": "ryucad.project", "project": project}),
        );
        for part in parts {
            put(
                &format!("parts/{part}/part.json"),
                serde_json::json!({"features": ["b"], "format": 1, "kind": "ryucad.part"}),
            );
            put(
                &format!("parts/{part}/features/b.json"),
                serde_json::json!({"format": 1, "kind": "ryucad.feature", "type": "box", "x": "1", "y": "1", "z": "1"}),
            );
        }
        for (asm, children) in assemblies {
            let mut ids = Vec::new();
            for (child, count) in *children {
                for k in 0..*count {
                    let f = format!("{child}{k}");
                    put(
                        &format!("parts/{asm}/features/{f}.json"),
                        serde_json::json!({"format": 4, "kind": "ryucad.feature", "type": "instance",
                            "part": child, "rev": "working",
                            "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}),
                    );
                    ids.push(f);
                }
            }
            put(
                &format!("parts/{asm}/part.json"),
                serde_json::json!({"features": ids, "format": 2, "kind": "ryucad.part", "part_kind": "assembly"}),
            );
        }
    }

    /// A ryucad project at `dir` laid out as `ryucad import buck.pcba.json`
    /// writes it (feature format 28, ryueda 9.B): a part `r0603`; a part
    /// `buck-board` holding the board blank; and the assembly `buck`,
    /// placing the board and two occurrences' models. The document is
    /// ryucad's committed fixture, whose source names project `00…0`
    /// (`pid(0)`).
    #[cfg(feature = "cad")]
    pub(crate) fn pcba_project(dir: &Path, project: &ProjectId) {
        let doc: &[u8] = include_bytes!("../../ryucad/tests/data/pcba/buck.pcba.json");
        cad_project(dir, project, &["r0603"], &[]);
        let put = |rel: &str, v: serde_json::Value| {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, crate::canonical::to_string(&v)).unwrap();
        };
        fs::create_dir_all(dir.join("imports")).unwrap();
        fs::write(dir.join("imports/buck.pcba.json"), doc).unwrap();
        let hash = blake3::hash(doc).to_hex().to_string();
        put(
            "parts/buck-board/part.json",
            serde_json::json!({"features": ["board"], "format": 1, "kind": "ryucad.part"}),
        );
        put(
            "parts/buck-board/features/board.json",
            serde_json::json!({"format": 28, "kind": "ryucad.feature", "type": "board_blank",
                "file": {"blake3": hash, "path": "imports/buck.pcba.json"}}),
        );
        let pose = serde_json::json!({"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]});
        put(
            "parts/buck/features/board.json",
            serde_json::json!({"format": 28, "kind": "ryucad.feature", "type": "instance",
                "part": "buck-board", "rev": "working", "fixed": true, "pose": pose}),
        );
        for occ in ["r1", "r2"] {
            put(
                &format!("parts/buck/features/{occ}.json"),
                serde_json::json!({"format": 28, "kind": "ryucad.feature", "type": "instance",
                    "part": "r0603", "rev": "working", "fixed": true, "pose": pose,
                    "pcba": {"file": "imports/buck.pcba.json", "occurrence": occ}}),
            );
        }
        put(
            "parts/buck/part.json",
            serde_json::json!({"features": ["board", "r1", "r2"], "format": 2,
                "kind": "ryucad.part", "part_kind": "assembly"}),
        );
    }

    /// #1658: an assembly a PCBA import made (feature format 28) reads;
    /// and (#1659) it says it is a PCBA's, naming the document's project.
    #[cfg(feature = "cad")]
    #[test]
    fn a_pcba_import_reads_as_a_pcba_assembly() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        pcba_project(&top.join("mech"), &pid(3));
        let mut disk = Disk::new(Index::scan(std::slice::from_ref(&top)), &top);
        let link = |part: &str| crate::item::Link {
            product: "ryucad".into(),
            project: pid(3),
            part: Id::parse(part, "part").unwrap(),
        };
        let r = disk.lines(&link("buck"), &At::Working).unwrap();
        let got: Vec<(String, u64)> = r
            .lines
            .iter()
            .map(|l| (l.part.to_string(), l.quantity))
            .collect();
        assert_eq!(got, [("buck-board".to_owned(), 1), ("r0603".to_owned(), 2)]);
        assert_eq!(
            r.shape,
            Shape::Pcba {
                project: Some(pid(0))
            }
        );
        let plain = disk.lines(&link("r0603"), &At::Working).unwrap();
        assert_eq!(plain.shape, Shape::Plain);
        // What ryuplm reads is the newest format ryucad writes.
        const { assert!(ryucad_doc::doc::files::FEATURE_FORMAT >= ryucad_doc::doc::blank::FORMAT) };
    }

    /// #1044: scans sharing their walks answer what separate scans do, in
    /// the same order, and walk each top once.
    #[test]
    fn shared_scans_answer_as_separate_ones_and_walk_each_top_once() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        let (a, b) = (top.join("a"), top.join("b"));
        cad_project(&a.join("mech"), &pid(3), &["bolt"], &[]);
        cad_project(&b.join("mech"), &pid(3), &["nut"], &[]);
        cad_project(&b.join("other"), &pid(5), &["pin"], &[]);
        let scans = Scans::default();
        for tops in [vec![a.clone(), top.clone()], vec![b.clone(), top.clone()]] {
            let shared = Index::scan_with(&tops, &scans);
            let alone = Index::scan(&tops);
            assert_eq!(shared.found, alone.found, "{tops:?}");
            assert_eq!(shared.searched, alone.searched);
        }
        // a and the top, then b: the top's walk was shared.
        assert_eq!(scans.walked(), 3);
        // The first folder holding an ID wins, as before.
        let ix = Index::scan_with(&[b.clone(), top.clone()], &scans);
        assert_eq!(ix.dir("ryucad", &pid(3)), Some(b.join("mech").as_path()));
    }

    /// #1044: the one walk finds what ryupdm's walk per manifest does,
    /// in its order, except inside a catalogue's items and documents.
    #[test]
    fn one_walk_finds_both_products_and_skips_a_catalogues_shards() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        let put = |rel: &str| {
            let p = top.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "{}").unwrap();
        };
        for f in [
            "a/ryucad.json",
            "a/inner/ryucad.json",
            "a/inner/ryueda.json",
            "b/c/ryueda.json",
            "b/ryucad.json",
            ".hidden/ryucad.json",
            "target/ryueda.json",
            "z/ryueda.json",
        ] {
            put(f);
        }
        let mut out = [Vec::new(), Vec::new()];
        projects_under(&top, [true, true], &mut out);
        for (k, (_, manifest)) in PRODUCTS.iter().enumerate() {
            let theirs = ryupdm::dependents::projects_under(&top, manifest).unwrap();
            assert_eq!(out[k], theirs, "{manifest}");
        }
        // A catalogue's shards aren't looked in; the rest of it is.
        put("cat/ryuplm.json");
        put("cat/items/ab/ryucad.json");
        put("cat/documents/ab/x/ryueda.json");
        put("cat/mech/ryucad.json");
        let mut out = [Vec::new(), Vec::new()];
        projects_under(&top.join("cat"), [true, true], &mut out);
        assert_eq!(out, [vec![top.join("cat/mech")], vec![]]);
    }

    #[test]
    fn projects_are_found_by_manifest_and_id() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        cad_project(&top.join("mech"), &pid(3), &["bolt"], &[]);
        cad_project(&top.join("copy"), &pid(3), &["bolt"], &[]);
        fs::create_dir_all(top.join("eda")).unwrap();
        fs::write(
            top.join("eda/ryueda.json"),
            format!(r#"{{"kind":"ryueda.project","project":"{}"}}"#, pid(4)),
        )
        .unwrap();
        fs::create_dir_all(top.join("eda/designs")).unwrap();
        fs::write(top.join("eda/designs/main.json"), "{}").unwrap();
        fs::create_dir_all(top.join("eda/properties")).unwrap();
        fs::write(
            top.join("eda/properties/main.json"),
            r#"{"format":1,"kind":"ryupdm.properties","number":"PCB-1"}"#,
        )
        .unwrap();
        let ix = Index::scan(std::slice::from_ref(&top));
        // The first folder in sorted order wins: copy before mech.
        assert_eq!(ix.dir("ryucad", &pid(3)), Some(top.join("copy").as_path()));
        assert_eq!(ix.dir("ryueda", &pid(4)), Some(top.join("eda").as_path()));
        assert_eq!(ix.dir("ryueda", &pid(3)), None);
        assert_eq!(ix.searched, std::slice::from_ref(&top));
        let id = |s: &str| Id::parse(s, "part").unwrap();
        let mech = crate::source::Folder(&top.join("mech"));
        assert!(part_exists(&mech, "ryucad", &id("bolt")));
        assert!(!part_exists(&mech, "ryucad", &id("nut")));
        let eda = crate::source::Folder(&top.join("eda"));
        assert!(part_exists(&eda, "ryueda", &id("main")));
        assert_eq!(
            number_of(&eda, "ryueda", &id("main")).as_deref(),
            Some("PCB-1")
        );
        assert_eq!(number_of(&mech, "ryucad", &id("bolt")), None);
        assert_eq!(manifest_of("ryudfm"), None);
    }

    /// What `ryueda bom` prints: a design placing a component of its own
    /// library, one of a library project by ID, one by an alias with no
    /// project, and one whose every occurrence is DNP.
    pub(crate) fn eda_stdout(lib: &ProjectId) -> String {
        serde_json::json!({"ok": true, "warnings": [], "result": {
        "schema": 1, "design": "main", "rev": "working", "columns": [], "findings": [],
        "lines": [
            {"part": "self/r10k", "revision": "working", "quantity": 3, "value": "10k",
             "footprint": "R0603", "refdes": "R1,R2,R3"},
            {"part": format!("{lib}:mcu"), "revision": "A", "quantity": 1, "value": "RP2040",
             "footprint": "QFN56", "refdes": "U1"},
            {"part": "passives/c100n", "revision": "working", "quantity": 2, "value": "100n",
             "footprint": "C0402", "refdes": "C1,C2"},
            {"part": "self/tp", "revision": "working", "quantity": 0, "value": "",
             "footprint": "TP", "refdes": ""}
        ]}})
        .to_string()
    }

    #[test]
    fn ryuedas_answer_reads_as_lines() {
        let id = |s: &str| Id::parse(s, "part").unwrap();
        let (lines, _) = eda_answer(eda_stdout(&pid(5)).as_bytes(), &pid(4)).unwrap();
        assert_eq!(
            lines,
            [
                RepLine {
                    key: "self/r10k\u{0}10k\u{0}R0603".into(),
                    project: Some(pid(4)),
                    part: id("r10k"),
                    quantity: 3,
                    find: None,
                    refdes: Some("R1,R2,R3".into()),
                },
                RepLine {
                    key: format!("{}:mcu\u{0}RP2040\u{0}QFN56", pid(5)),
                    project: Some(pid(5)),
                    part: id("mcu"),
                    quantity: 1,
                    find: None,
                    refdes: Some("U1".into()),
                },
                RepLine {
                    key: "passives/c100n\u{0}100n\u{0}C0402".into(),
                    project: None,
                    part: id("c100n"),
                    quantity: 2,
                    find: None,
                    refdes: Some("C1,C2".into()),
                },
            ]
        );
        for bad in [
            "not json".to_owned(),
            r#"{"ok": false, "error": {"code": "not_found", "message": "no design"}}"#.to_owned(),
            r#"{"ok": true, "result": {"schema": 2, "lines": []}}"#.to_owned(),
        ] {
            let e = eda_answer(bad.as_bytes(), &pid(4)).unwrap_err();
            assert_eq!(e.code, Code::ItemLinkUnresolved, "{bad}");
        }
    }

    /// #2550: what ryueda couldn't read is kept, whatever its code.
    #[test]
    fn ryuedas_problems_are_kept() {
        let mut v: Value = serde_json::from_str(&eda_stdout(&pid(5))).unwrap();
        v["result"]["problems"] = serde_json::json!([
            {"code": "format_too_new", "message": "this file has format 99; this ryueda reads up to 9",
             "details": {"path": "boards/main/board.json", "format": 99, "supported": 9}},
            {"code": "a_later_ryuedas", "message": "it broke", "details": {"path": "x.json"}},
        ]);
        let (lines, unread) = eda_answer(v.to_string().as_bytes(), &pid(4)).unwrap();
        assert_eq!(lines.len(), 3);
        let link = crate::item::Link {
            product: "ryueda".into(),
            project: pid(4),
            part: Id::parse("main", "part").unwrap(),
        };
        let id = Id::parse("0000000000001", "item").unwrap();
        let f: Vec<_> = unread
            .iter()
            .map(|u| u.fault(&id, &link, "working"))
            .collect();
        assert!(
            f.iter()
                .all(|f| f.is_error() && f.error.code == Code::BomUnread)
        );
        let m = &f[0].error.message;
        assert!(m.contains("boards/main/board.json"), "{m}");
        assert!(
            m.contains("format 99, and this ryueda reads up to 9"),
            "{m}"
        );
        assert_eq!(f[0].error.details["supported"], 9);
        assert!(f[1].error.message.contains("x.json"));
        assert!(f[1].error.message.contains("it broke"));
        assert!(f[1].error.details.get("supported").is_none());
    }

    #[test]
    fn lines_held_in_memory_and_a_missing_executable() {
        let link = crate::item::Link {
            product: "ryueda".into(),
            project: pid(4),
            part: Id::parse("main", "part").unwrap(),
        };
        let mut fixed = Fixed::default();
        let e = fixed.lines(&link, &At::Working).unwrap_err();
        assert_eq!(e.code, Code::ItemLinkUnresolved);
        fixed.0.insert(
            ("ryueda".into(), pid(4), link.part.clone()),
            eda_answer(eda_stdout(&pid(5)).as_bytes(), &pid(4))
                .unwrap()
                .0,
        );
        let r = fixed.lines(&link, &At::Commit("abc".into())).unwrap();
        assert_eq!((r.lines.len(), r.rev.as_str()), (3, "abc"));
        // An executable that isn't there is a typed error, never a panic.
        let e = eda_lines_with(
            std::path::Path::new("/no/such/ryueda"),
            std::path::Path::new("."),
            &pid(4),
            &link.part,
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::ItemLinkUnresolved);
        assert!(e.message.contains("RYUEDA_EXE"), "{}", e.message);
    }

    /// #1657: a ryueda board (`boards/<id>/board.json`) is a part links name.
    #[test]
    fn a_ryueda_board_is_a_part_links_name() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("boards/mi637mewmf")).unwrap();
        fs::write(d.path().join("boards/mi637mewmf/board.json"), "{}").unwrap();
        let src = crate::source::Folder(d.path());
        let id = Id::parse("mi637mewmf", "part").unwrap();
        assert!(part_exists(&src, "ryueda", &id));
        assert!(!part_exists(&src, "ryucad", &id));
    }

    /// #1657: ryueda's line for a bare board (`kind: board`) is the
    /// design's own project's board; without the kind, `board/` is a
    /// library alias of no known project.
    #[test]
    fn a_bare_boards_line_is_the_designs_own_board() {
        let out = serde_json::json!({"ok": true, "result": {"schema": 1, "lines": [
            {"part": "board/mi637mewmf", "quantity": 1, "value": "buck", "footprint": "",
                "refdes": "", "kind": "board"},
            {"part": "board/r10k", "quantity": 2, "value": "10k", "footprint": "R0603",
                "refdes": "R1,R2"},
        ]}});
        let (lines, _) = eda_answer(out.to_string().as_bytes(), &pid(4)).unwrap();
        assert_eq!(
            (lines[0].project.clone(), lines[0].part.to_string()),
            (Some(pid(4)), "mi637mewmf".to_owned())
        );
        assert_eq!(
            (lines[1].project.clone(), lines[1].part.to_string()),
            (None, "r10k".to_owned())
        );
        assert_ne!(lines[0].key, lines[1].key);
    }

    #[cfg(feature = "cad")]
    #[test]
    fn a_reference_part_is_no_line() {
        let d = tempfile::tempdir().unwrap();
        let mech = d.path().canonicalize().unwrap().join("mech");
        cad_project(
            &mech,
            &pid(3),
            &["bolt", "can", "stud"],
            &[("crusher", &[("bolt", 4), ("can", 3), ("stud", 3)])],
        );
        for part in ["can", "stud"] {
            fs::write(
                mech.join(format!("parts/{part}/properties.json")),
                crate::canonical::to_string(&serde_json::json!(
                    {"format": 3, "kind": "ryupdm.properties", "role": "reference"}
                )),
            )
            .unwrap();
        }
        let src = crate::source::Folder(&mech);
        let project = ryucad_doc::doc::project::Project::load_from(&mech, &src).unwrap();
        let mut cache = ryupdm::structure::Cache::new();
        let crusher = Id::parse("crusher", "part").unwrap();
        let (lines, _) = cad_lines(&src, &project, &mut cache, &pid(3), &crusher).unwrap();
        let got: Vec<(String, u64)> = lines
            .iter()
            .map(|l| (l.part.to_string(), l.quantity))
            .collect();
        assert_eq!(got, [("bolt".into(), 4)]);
        // #2261: where the linked project declares its own `role`, its word
        // "reference" isn't ours, whatever the catalogue declares.
        fs::write(
            mech.join("ryupdm.json"),
            crate::canonical::to_string(&serde_json::json!(
                {"format": 1, "kind": "ryupdm.config", "properties": {"role": {"type": "string"}}}
            )),
        )
        .unwrap();
        let mut cache = ryupdm::structure::Cache::new();
        let (lines, _) = cad_lines(&src, &project, &mut cache, &pid(3), &crusher).unwrap();
        assert_eq!(lines.len(), 3);
    }

    #[cfg(feature = "cad")]
    #[test]
    fn ryucad_lines_are_the_assemblys_children() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        cad_project(
            &top.join("mech"),
            &pid(3),
            &["bolt", "plate"],
            &[("frame", &[("bolt", 4), ("plate", 1)])],
        );
        let src = crate::source::Folder(&top.join("mech"));
        let id = |s: &str| Id::parse(s, "part").unwrap();
        let project =
            ryucad_doc::doc::project::Project::load_from(&top.join("mech"), &src).unwrap();
        let mut cache = ryupdm::structure::Cache::new();
        let (lines, _) = cad_lines(&src, &project, &mut cache, &pid(3), &id("frame")).unwrap();
        let got: Vec<(String, Option<ProjectId>, u64)> = lines
            .iter()
            .map(|l| (l.part.to_string(), l.project.clone(), l.quantity))
            .collect();
        assert_eq!(
            got,
            [
                ("bolt".into(), Some(pid(3)), 4),
                ("plate".into(), Some(pid(3)), 1)
            ]
        );
        // A plain part has no lines.
        assert!(
            cad_lines(&src, &project, &mut cache, &pid(3), &id("bolt"))
                .unwrap()
                .0
                .is_empty()
        );
        // Through the disk reader, found by the index, read once.
        let mut disk = Disk::new(Index::scan(std::slice::from_ref(&top)), &top);
        let link = crate::item::Link {
            product: "ryucad".into(),
            project: pid(3),
            part: id("frame"),
        };
        let r = disk.lines(&link, &At::Working).unwrap();
        assert_eq!((r.lines.len(), r.rev.as_str()), (2, "working"));
        let gone = crate::item::Link {
            product: "ryucad".into(),
            project: pid(9),
            part: id("frame"),
        };
        assert_eq!(
            disk.lines(&gone, &At::Working).unwrap_err().code,
            Code::ItemLinkUnresolved
        );
        // A ryueda component (no designs/<id>.json) is a leaf: no executable run.
        std::fs::create_dir_all(top.join("lib")).unwrap();
        std::fs::write(
            top.join("lib/ryueda.json"),
            format!(r#"{{"project":"{}"}}"#, pid(6)),
        )
        .unwrap();
        let mut disk = Disk::new(Index::scan(std::slice::from_ref(&top)), &top);
        let comp = crate::item::Link {
            product: "ryueda".into(),
            project: pid(6),
            part: id("r10k"),
        };
        assert!(disk.lines(&comp, &At::Working).unwrap().lines.is_empty());
    }

    /// #1656: forty links into one ryucad project load it once at the
    /// working files and once at a commit, however many parts they name.
    #[cfg(feature = "cad")]
    #[test]
    fn a_project_is_loaded_once_per_revision_however_many_links_name_it() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        let parts: Vec<String> = (0..40).map(|k| format!("p{k}")).collect();
        let names: Vec<&str> = parts.iter().map(String::as_str).collect();
        cad_project(&top.join("mech"), &pid(3), &names, &[]);
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .current_dir(&top)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "forty parts"]);
        let repo = gix::discover(&top).unwrap();
        let commit = commit_hex(&repo, "HEAD").unwrap();
        let mut disk = Disk::new(Index::scan(std::slice::from_ref(&top)), &top);
        for at in [At::Working, At::Commit(commit)] {
            for p in &parts {
                let link = crate::item::Link {
                    product: "ryucad".into(),
                    project: pid(3),
                    part: Id::parse(p, "part").unwrap(),
                };
                let r = disk.lines(&link, &at).unwrap();
                assert!(r.lines.is_empty(), "a plain part is a leaf");
            }
        }
        assert_eq!(
            disk.loads, 2,
            "once at the working files, once at the commit"
        );
    }

    #[cfg(not(feature = "cad"))]
    #[test]
    fn without_cad_ryucad_links_are_unresolved() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        cad_project(
            &top.join("mech"),
            &pid(3),
            &["bolt"],
            &[("frame", &[("bolt", 1)])],
        );
        let mut disk = Disk::new(Index::scan(std::slice::from_ref(&top)), &top);
        let link = crate::item::Link {
            product: "ryucad".into(),
            project: pid(3),
            part: Id::parse("frame", "part").unwrap(),
        };
        let e = disk.lines(&link, &At::Working).unwrap_err();
        assert!(e.message.contains("feature cad"), "{}", e.message);
    }

    #[test]
    fn a_ryueda_design_is_looked_for_at_the_commit_read() {
        // A design committed, then deleted from the work tree: read at the
        // commit, it has a BOM (so the executable is run, and here fails:
        // unresolved), never the working tree's "no design, a leaf".
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        let eda = top.join("eda");
        fs::create_dir_all(eda.join("designs")).unwrap();
        fs::write(
            eda.join("ryueda.json"),
            format!(r#"{{"project":"{}"}}"#, pid(4)),
        )
        .unwrap();
        fs::write(eda.join("designs/main.json"), "{}").unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .current_dir(&top)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "a design"]);
        let repo = gix::discover(&top).unwrap();
        let commit = commit_hex(&repo, "HEAD").unwrap();
        fs::remove_file(eda.join("designs/main.json")).unwrap();
        // SAFETY: no other test reads RYUEDA_EXE.
        unsafe { std::env::set_var(RYUEDA_EXE, "/no/such/ryueda") };
        let link = crate::item::Link {
            product: "ryueda".into(),
            project: pid(4),
            part: Id::parse("main", "part").unwrap(),
        };
        let mut disk = Disk::new(Index::scan(std::slice::from_ref(&top)), &top);
        assert!(disk.lines(&link, &At::Working).unwrap().lines.is_empty());
        let e = disk.lines(&link, &At::Commit(commit)).unwrap_err();
        assert_eq!(e.code, Code::ItemLinkUnresolved);
        assert_eq!(e.details["product"], "ryueda");
    }
}
