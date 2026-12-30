//! Manufacturing (ryucad 50.C, design 1500 phases 5 and 6): how a part is
//! made (`manufacture.json`, `manufacture.set`) and the package a shop's
//! upload page takes (`manufacture.package`), built through the methods
//! agents call, as release packages are.

use crate::doc::id::Id;
use crate::doc::manufacture::{MANUFACTURE, ManufactureFile};
use crate::doc::project::part_dir;
use crate::error::{Code, Error, Result};
use crate::part::{check_revision, part_id};
use crate::session::Session;
use serde_json::{Value, json};

/// The part's file as it stands: none is the empty file; refused while
/// it doesn't read.
pub(crate) fn current(session: &Session, part: &Id) -> Result<ManufactureFile> {
    match &session.project().part(part)?.manufacture {
        None => Ok(ManufactureFile::default()),
        Some(Ok(f)) => Ok(f.clone()),
        Some(Err(e)) => Err(e.clone()),
    }
}

/// The file's fields alone, as an answer gives them.
fn fields(f: &ManufactureFile) -> Value {
    let mut v = f.to_json();
    let m = v.as_object_mut().expect("an object");
    m.remove("format");
    m.remove("kind");
    v
}

/// `manufacture.set`: each given field set (`""` clears it), the file
/// written, or removed when no field is left.
pub fn set(
    session: &mut Session,
    part: &str,
    given: [(&str, Option<String>); 6],
    expected: Option<&str>,
) -> Result<Value> {
    let id = part_id(part)?;
    check_revision(session.project().part(&id)?, expected)?;
    if given.iter().all(|(_, v)| v.is_none()) {
        return Err(Error::new(
            Code::Usage,
            "give at least one of --process, --method, --material, --finish, --colour, --note (\"\" clears one)",
        ));
    }
    let mut file = current(session, &id)?;
    for (field, v) in given {
        if let Some(v) = v {
            file.set(field, Some(v))?;
        }
    }
    file.check_method()?;
    let at = part_dir(session.root(), &id).join(MANUFACTURE);
    if file.is_empty() {
        if at.exists() {
            session.remove_file(&at)?;
        }
    } else {
        session.write_json(&at, &file.to_json())?;
    }
    session.reload()?;
    let p = session.project().part(&id)?;
    Ok(json!({"part": id, "manufacture": fields(&file), "revision": p.revision}))
}

/// A file a process's package holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// `<n>.step`: AP214, millimetres.
    Step,
    /// `drawings/<drawing>.pdf`, every drawing of the part.
    Drawings,
    /// `<n>-flat.dxf`: millimetres, bend notes on.
    FlatDxf,
    /// `<n>.stl`: binary, the export's default chord and angle.
    Stl,
}

/// A process a service takes, and the files it takes for it.
#[derive(Debug)]
pub struct Process {
    pub name: &'static str,
    pub files: &'static [Made],
}

/// A shop's service.
#[derive(Debug)]
pub struct Service {
    pub name: &'static str,
    pub processes: &'static [Process],
}

/// The services a package is made for: the only code that names them
/// (design 1500), as `components::CONNECTORS` names JLCMC. A service's
/// first process is its default.
pub const SERVICES: [Service; 2] = [
    Service {
        name: "jlccnc",
        processes: &[
            Process {
                name: "cnc",
                files: &[Made::Step, Made::Drawings],
            },
            Process {
                name: "sheet_metal",
                files: &[Made::Step, Made::Drawings, Made::FlatDxf],
            },
        ],
    },
    Service {
        name: "jlc3dp",
        processes: &[Process {
            name: "print",
            files: &[Made::Step, Made::Stl],
        }],
    },
];

/// The service `name`; `invalid_param` listing those there are.
pub fn service(name: &str) -> Result<&'static Service> {
    SERVICES.iter().find(|s| s.name == name).ok_or_else(|| {
        let names: Vec<&str> = SERVICES.iter().map(|s| s.name).collect();
        Error::new(
            Code::InvalidParam,
            format!("no service {name}: --for takes {}", names.join(", ")),
        )
        .with("param", "for")
        .with("known", names)
    })
}

impl Service {
    /// Its process `name`; `invalid_param` listing those it takes.
    pub fn process(&self, name: &str) -> Result<&'static Process> {
        // `self` is one of `SERVICES`, so its processes are 'static.
        let me = SERVICES
            .iter()
            .find(|s| s.name == self.name)
            .expect("a service");
        me.processes.iter().find(|p| p.name == name).ok_or_else(|| {
            let takes: Vec<&str> = me.processes.iter().map(|p| p.name).collect();
            Error::new(
                Code::InvalidParam,
                format!(
                    "{} takes no {name}: it takes {}",
                    self.name,
                    takes.join(", ")
                ),
            )
            .with("param", "process")
            .with("known", takes)
        })
    }
}

/// The process a package is made by: `asked`, else the file's, else
/// `sheet_metal` when `sheet` reads the part a bent sheet (`Ok(true)`)
/// and the service takes it, else the service's first: a flat sheet
/// (`Ok(false)`) defaults to the first, as a block does. A sheet
/// process asked or filed for a flat sheet is fine (a laser-cut plate);
/// only a part `sheet.get` reads no sheet at all (`Err`) is
/// `manufacture_not_sheet`.
pub fn choose(
    service: &'static Service,
    part: &str,
    asked: Option<&str>,
    file: &ManufactureFile,
    sheet: &std::result::Result<bool, Error>,
) -> Result<&'static Process> {
    let named = asked.or(file.process.as_deref());
    let p = match named {
        Some(n) => service.process(n)?,
        None => match (sheet, service.process("sheet_metal")) {
            (Ok(true), Ok(p)) => p,
            _ => {
                &SERVICES
                    .iter()
                    .find(|s| s.name == service.name)
                    .expect("a service")
                    .processes[0]
            }
        },
    };
    if p.name == "sheet_metal"
        && let Err(e) = sheet
    {
        let reason = e
            .details
            .get("reason")
            .cloned()
            .unwrap_or(json!("not_sheet"));
        return Err(Error::new(
            Code::ManufactureNotSheet,
            format!("{part} isn't a sheet the sheet recognizer reads ({}): package it as cnc, or make it a sheet", reason.as_str().unwrap_or("not_sheet")),
        )
        .with("part", part)
        .with("process", "sheet_metal")
        .with("reason", reason));
    }
    Ok(p)
}

/// What a package is built from.
#[derive(Clone, Debug, PartialEq)]
pub struct Revision {
    /// The release's label; none for the working files.
    pub label: Option<String>,
    /// The release's official commit, or HEAD's for the working files
    /// (none before the first commit).
    pub commit: Option<String>,
    /// The content hash: the release's, or the working files'.
    pub content: String,
    pub released: bool,
}

impl Revision {
    /// The label, or `working`: as the file name and summary name it.
    pub fn name(&self) -> &str {
        self.label.as_deref().unwrap_or("working")
    }

    /// The revision every request is asked at: the official commit, or
    /// none for the working files.
    pub fn rev(&self) -> Option<&str> {
        if self.released {
            self.commit.as_deref()
        } else {
            None
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"label": self.name(), "commit": self.commit, "content": self.content,
               "released": self.released})
    }
}

/// The revision `rev` names: none for the working files, a release's
/// label (`A` or `label:A`) for that official release; anything else is
/// `invalid_param`.
pub fn revision(session: &mut Session, part: &Id, rev: Option<&str>) -> Result<Revision> {
    let Some(rev) = rev.filter(|r| *r != "working") else {
        let commit = crate::git::repo(session.root())
            .ok()
            .and_then(|r| r.head_commit());
        let content = ryupdm::content::hash(&session.files(), part)?;
        return Ok(Revision {
            label: None,
            commit,
            content,
            released: false,
        });
    };
    let label = rev.strip_prefix("label:").unwrap_or(rev);
    let is_label = !label.is_empty()
        && label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
        && !label.contains("~")
        && label != "HEAD";
    if !is_label {
        return Err(Error::new(
            Code::InvalidParam,
            format!("--rev {rev} is no release label: a package is ordered at a release (--rev A) or from the working files (no --rev)"),
        )
        .with("param", "rev")
        .with("rev", rev));
    }
    let (label, commit, content) = crate::package::official_release(session, part, label)?;
    Ok(Revision {
        label: Some(label),
        commit: Some(commit),
        content,
        released: true,
    })
}

/// A length in metres as millimetres, to a tenth of a micrometre:
/// rounding's dust off.
fn mm(m: f64) -> f64 {
    (m * 1e7).round() / 1e4
}

/// The union of the part's solids' boxes at `rev`, in millimetres; null
/// for a part with no solid.
fn box_mm(session: &mut Session, part: &Id, rev: Option<&str>) -> Result<Value> {
    let (_, s) = session.at(rev)?;
    let model = s.model(part, &crate::doc::assembly::Rev::Working)?;
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for o in &model.occurrences {
        for sd in &o.solids {
            if let Some((a, b)) = crate::inspect::body_extent(&sd.built.body) {
                for k in 0..3 {
                    lo[k] = lo[k].min(a[k]);
                    hi[k] = hi[k].max(b[k]);
                }
            }
        }
    }
    if lo[0] > hi[0] {
        return Ok(Value::Null);
    }
    Ok(json!({"min_mm": lo.map(mm), "max_mm": hi.map(mm),
              "size_mm": [mm(hi[0] - lo[0]), mm(hi[1] - lo[1]), mm(hi[2] - lo[2])]}))
}

/// The PDM text property `key` of `part` at `rev`.
fn prop(session: &mut Session, part: &Id, rev: Option<&str>, key: &str) -> Result<Option<String>> {
    let (_, s) = session.at(rev)?;
    Ok(ryupdm::props::read(&s.files(), part)
        .ok()
        .and_then(|p| p.values.get(key).and_then(Value::as_str).map(str::to_owned)))
}

/// What is ordered and what it is: the part, number and name; the
/// material (the file's words, else the PDM material), finish, colour
/// and note; the box; volume and mass with their bounds (`mass`). A shop
/// is never given a volume that says nothing: `mass_uncertain` (#2424).
pub fn what(session: &mut Session, part: &Id, rev: &Revision) -> Result<Value> {
    let at = rev.rev();
    let file = {
        let (_, s) = session.at(at)?;
        current(s, part)?
    };
    let number = prop(session, part, at, "number")?.unwrap_or_else(|| part.to_string());
    let name = prop(session, part, at, "name")?;
    let material = match &file.material {
        Some(m) => Some(m.clone()),
        None => prop(session, part, at, "material")?,
    };
    let m = crate::mass::run(session, part.as_str(), None, at)?;
    let (volume, bound) = (&m["volume"]["m3"], &m["volume"]["bound_m3"]);
    if crate::mass::meaningless(ryukei::measure::Value::Bounded {
        value: volume.as_f64().unwrap_or(f64::NAN),
        bound: bound.as_f64().unwrap_or(0.0),
    }) {
        let solids: Vec<&Value> = m["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["code"] == json!(Code::MassUncertain))
            .map(|w| &w["of"])
            .collect();
        return Err(Error::new(
            Code::MassUncertain,
            format!("{part} isn't packaged: ryucad can't vouch for its volume and mass, whose error may be as large as they are, and a shop quotes from them (`ryucad mass {part}`)"),
        )
        .with("part", part)
        .with("solids", solids)
        .with("volume_m3", volume)
        .with("bound_m3", bound));
    }
    let mut v = json!({
        "part": part,
        "number": number,
        "name": name,
        "revision": rev.to_json(),
        "material": material,
        "finish": file.finish,
        "colour": file.colour,
        "note": file.note,
        "box": box_mm(session, part, at)?,
        "volume": m["volume"],
    });
    if let Some(mass) = m.get("mass") {
        v["mass"] = mass.clone();
        v["density"] = m["parts"][0]["density"].clone();
    }
    Ok(v)
}

/// `sheet.get` of `part`: `Ok(Ok(answer))` for a sheet, `Ok(Err(why))`
/// when the recognizer reads none (`sheet_metal_failed`, or a part of
/// several solids none of which, or more than one, a base flange founds:
/// `reason` `several_solids`), and `Err` for anything else.
pub fn sheet_read(
    session: &mut Session,
    part: &Id,
    rev: &Revision,
) -> Result<std::result::Result<Value, Error>> {
    sheet_at(session, part, rev.rev())
}

/// [`sheet_read`] at any revision.
pub(crate) fn sheet_at(
    session: &mut Session,
    part: &Id,
    rev: Option<&str>,
) -> Result<std::result::Result<Value, Error>> {
    match crate::sheet_metal::report::get(session, part.as_str(), None, rev) {
        Ok(v) => Ok(Ok(v)),
        Err(e) if e.code == Code::SheetMetalFailed => Ok(Err(e)),
        Err(e)
            if e.code == Code::InvalidParam && e.details.get("param") == Some(&json!("solid")) =>
        {
            Ok(Err(e.with("reason", "several_solids")))
        }
        Err(e) => Err(e),
    }
}

/// Whether a `sheet.get` answer has a bend: only a bent sheet defaults to
/// `sheet_metal`, since the recognizer reads a plain block as a flat
/// sheet as thick as it is.
pub fn bent(read: &Value) -> bool {
    read["bends"].as_array().is_some_and(|b| !b.is_empty())
}

/// A sheet's summary: thickness, bend count, each bend's inside radius
/// and angle, and the flat's box (`flat.get`); none for a part the
/// recognizer reads no sheet. No box for a flat a failing feature is
/// missing from: the package's own STEP and DXF refuse it, each named.
pub fn sheet(session: &mut Session, part: &Id, rev: &Revision) -> Result<Option<Value>> {
    let Ok(r) = sheet_read(session, part, rev)? else {
        return Ok(None);
    };
    let flat = match crate::sheet_metal::flat::get(
        session,
        part.as_str(),
        None,
        rev.rev(),
        &crate::sheet_metal::flat::Options::default(),
    ) {
        Err(e) if e.code == Code::ExportFailed => Value::Null,
        flat => flat?,
    };
    let m = |v: &Value| v.as_f64().map(mm);
    let bends: Vec<Value> = r["bends"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| json!({"bend": b["bend"], "radius_mm": m(&b["radius_m"]), "angle_deg": b["angle_deg"]}))
        .collect();
    Ok(Some(json!({
        "solid": r["solid"],
        "thickness_mm": m(&r["thickness_m"]),
        "bend_count": bends.len(),
        "bends": bends,
        "flat_box_mm": flat["box_mm"],
    })))
}

/// Every tapped hole by spec with its count, and every hole with a fit,
/// from `holes.list` (one row per placed instance, so patterns count).
pub fn threads_and_fits(
    session: &mut Session,
    part: &Id,
    rev: &Revision,
) -> Result<(Value, Value)> {
    let holes = crate::holes::list(session, part, rev.rev())?;
    let mut threads: std::collections::BTreeMap<&str, u64> = Default::default();
    let mut fits: std::collections::BTreeMap<&str, u64> = Default::default();
    for r in &holes.rows {
        if r.sizes.thread.is_some() {
            *threads.entry(r.spec.as_str()).or_default() += 1;
        }
        if r.sizes.fit.is_some() {
            *fits.entry(r.spec.as_str()).or_default() += 1;
        }
    }
    let list = |m: std::collections::BTreeMap<&str, u64>| -> Value {
        m.into_iter()
            .map(|(spec, count)| json!({"spec": spec, "count": count}))
            .collect()
    };
    Ok((list(threads), list(fits)))
}

/// Families whose internal thread is loose hardware, never pressed into
/// a part: a nut on a screw's end, a T-nut in a slot.
const LOOSE: [&str; 2] = ["hex_nut", "slot_t_nut"];

/// The inserts of `part` in assembly `within`, found through its joints
/// (question Q2313): each component's internal thread (not [`LOOSE`]) whose
/// span along its joint's axis overlaps one of `part`'s members' by more
/// than the linear resolution, so it sits in that hole. Counted per
/// occurrence of `part` by MPN (else the component's part ID). When the
/// occurrences' lists differ, `manufacture_inserts_differ` lists each,
/// and the first occurrence's is answered.
pub fn inserts(
    session: &mut Session,
    part: &Id,
    within: &str,
    rev: &Revision,
    warnings: &mut Vec<Value>,
) -> Result<Value> {
    use crate::doc::files::PartKind;
    use std::collections::BTreeMap;
    let asm = part_id(within)?;
    let at = rev.rev();
    {
        let (_, s) = session.at(at)?;
        let p = s.project().part(&asm)?;
        if crate::part::part_kind(p) != PartKind::Assembly {
            return Err(
                Error::new(Code::InvalidParam, format!("--in {asm} is no assembly"))
                    .with("param", "in")
                    .with("part", &asm),
            );
        }
    }
    let joints = crate::fasteners::joints(session, &asm, at, crate::fasteners::Options::default())?;
    let (_, s) = session.at(at)?;
    let model = s.model(&asm, &crate::doc::assembly::Rev::Working)?;
    type Count = BTreeMap<(String, String), u64>;
    let mut by: BTreeMap<Vec<Id>, Count> = model
        .occurrences
        .iter()
        .filter(|o| o.part == *part)
        .map(|o| (o.path.clone(), Count::new()))
        .collect();
    if by.is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{asm} doesn't place {part}: --in names an assembly that places it"),
        )
        .with("param", "in")
        .with("part", part)
        .with("value", &asm));
    }
    let tol = ryukei::tol::LINEAR_RESOLUTION;
    for j in &joints.joints {
        for host in j.members.iter().filter(|m| m.member.part == *part) {
            for t in j.members.iter().filter(|m| {
                m.member.kind == crate::fasteners::Kind::Thread && m.member.part != *part
            }) {
                let overlap = t.far.min(host.far) - t.near.max(host.near);
                if overlap <= tol {
                    continue;
                }
                let Some((_, c)) =
                    crate::components::component_of(s.project().part(&t.member.part)?)
                else {
                    continue;
                };
                if LOOSE.contains(&c.family.as_str()) {
                    continue;
                }
                let mpn = c
                    .supplier
                    .as_ref()
                    .map_or_else(|| t.member.part.to_string(), |x| x.mpn.clone());
                if let Some(count) = by.get_mut(&host.member.occurrence) {
                    *count.entry((mpn, t.member.part.to_string())).or_default() += 1;
                }
            }
        }
    }
    let list = |c: &Count| -> Value {
        c.iter()
            .map(|((mpn, p), n)| json!({"mpn": mpn, "part": p, "count": n}))
            .collect()
    };
    let lists: Vec<(String, Value)> = by
        .iter()
        .map(|(path, c)| (crate::fasteners::occurrence(&asm, path), list(c)))
        .collect();
    if lists.iter().any(|(_, l)| *l != lists[0].1) {
        warnings.push(json!({
            "code": Code::ManufactureInsertsDiffer,
            "message": format!("{part}'s occurrences in {asm} carry different inserts: the summary takes {}'s", lists[0].0),
            "part": part,
            "assembly": asm,
            "occurrences": lists.iter().map(|(o, l)| json!({"occurrence": o, "inserts": l})).collect::<Vec<_>>(),
        }));
    }
    Ok(lists[0].1.clone())
}

/// The summary's kind and format.
pub const SUMMARY_KIND: &str = "ryucad.manufacture_summary";
pub const SUMMARY_FORMAT: u64 = 1;

/// What `manufacture.package` was asked for.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub part: String,
    /// `--for`: a service of [`SERVICES`].
    pub service: String,
    pub process: Option<String>,
    pub quantity: Option<u64>,
    /// A release label, or none for the working files.
    pub rev: Option<String>,
    /// `--in`: an assembly placing the part, for its inserts.
    pub within: Option<String>,
    /// A `.zip` to write, or a folder (one that exists, or a path ending
    /// in `/`).
    pub out: Option<String>,
    /// A folder to write the default name into.
    pub into: Option<String>,
}

/// A package built in memory.
#[derive(Debug)]
pub struct Built {
    pub summary: Value,
    /// Its files in the zip's order: `summary.json`, then path order.
    pub files: Vec<(String, Vec<u8>)>,
    pub warnings: Vec<Value>,
    /// `<number>-<rev>-<service>.zip`.
    pub file_name: String,
}

impl Built {
    pub fn zip(&self) -> Result<Vec<u8>> {
        let entries: Vec<(&str, &[u8])> = self
            .files
            .iter()
            .map(|(p, b)| (p.as_str(), b.as_slice()))
            .collect();
        ryupdm::package::zip::write(&entries).map_err(|e| {
            Error::new(
                Code::PackageFailed,
                format!("the package can't be zipped: {}", e.0),
            )
        })
    }
}

/// Builds `ask`'s package in memory, `version` naming ryucad where STL's
/// header does (the goldens pin it).
pub fn build(session: &mut Session, ask: &Ask, version: &str) -> Result<Built> {
    let part = part_id(&ask.part)?;
    let service = service(&ask.service)?;
    if crate::part::part_kind(session.project().part(&part)?)
        == crate::doc::files::PartKind::Assembly
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{part} is an assembly: package its made parts one by one"),
        )
        .with("param", "part")
        .with("part", &part));
    }
    if ask.quantity == Some(0) {
        return Err(
            Error::new(Code::InvalidParam, "--quantity is at least 1").with("param", "quantity")
        );
    }
    let rev = revision(session, &part, ask.rev.as_deref())?;
    let at = rev.rev().map(str::to_owned);
    let file = {
        let (_, s) = session.at(at.as_deref())?;
        current(s, &part)?
    };
    // The sheet is read only when the process could be sheet metal: a
    // print or a machined part of several solids is no sheet question.
    let named = ask.process.as_deref().or(file.process.as_deref());
    let could_be_sheet = match named {
        Some(n) => n == "sheet_metal",
        None => service.process("sheet_metal").is_ok(),
    };
    let read = if could_be_sheet {
        sheet_read(session, &part, &rev)?.map(|v| bent(&v))
    } else {
        Ok(false)
    };
    let process = choose(service, part.as_str(), ask.process.as_deref(), &file, &read)?;
    let mut warnings = Vec::new();
    if !rev.released {
        let state = crate::release::state_of(session, &part);
        warnings.push(json!({
            "code": Code::ManufactureUnreleased,
            "message": format!("{part} is packaged from its working files, not a release: --rev <label> orders a release"),
            "part": part,
            "state": state["state"],
        }));
    }
    let mut summary = what(session, &part, &rev)?;
    summary["kind"] = json!(SUMMARY_KIND);
    summary["format"] = json!(SUMMARY_FORMAT);
    summary["service"] = json!(service.name);
    summary["process"] = json!(process.name);
    // The method is the file's process's: another one asked for has none.
    if file.process.as_deref() == Some(process.name) {
        summary["method"] = json!(file.method);
    }
    summary["quantity"] = json!(ask.quantity.unwrap_or(1));
    if process.name == "sheet_metal" {
        summary["sheet"] = json!(sheet(session, &part, &rev)?);
    }
    let (threads, fits) = threads_and_fits(session, &part, &rev)?;
    summary["threads"] = threads;
    summary["fits"] = fits;
    if let Some(w) = &ask.within {
        summary["inserts"] = inserts(session, &part, w, &rev, &mut warnings)?;
    }
    // Nulls out: canonical JSON keeps only what the part has.
    if let Some(m) = summary.as_object_mut() {
        m.retain(|_, v| !v.is_null());
    }
    if summary["material"].is_null() {
        warnings.push(json!({
            "code": Code::ManufactureNoMaterial,
            "message": format!("{part} names no material: `ryucad manufacture set {part} --material <TEXT>`, or its PDM material"),
            "part": part,
        }));
    }
    let number = summary["number"].as_str().expect("a number").to_owned();
    let stem = crate::package::file_safe(&number);
    let drawings: Vec<Id> = {
        let (_, s) = session.at(at.as_deref())?;
        s.project().part(&part)?.drawings.keys().cloned().collect()
    };
    let (tapped, fitted) = (
        summary["threads"].as_array().map_or(0, |t| {
            t.iter().filter_map(|x| x["count"].as_u64()).sum::<u64>()
        }),
        summary["fits"].as_array().map_or(0, |t| {
            t.iter().filter_map(|x| x["count"].as_u64()).sum::<u64>()
        }),
    );
    if process.name == "cnc" && drawings.is_empty() && tapped + fitted > 0 {
        warnings.push(json!({
            "code": Code::ManufactureNeedsDrawing,
            "message": format!("{part} has {tapped} tapped and {fitted} fitted holes and no drawing: a shop quotes threads and tolerances from the drawing (`ryucad drawing create {part} d --views standard`)"),
            "part": part,
            "threads": tapped,
            "fits": fitted,
        }));
    }
    let count: usize = process
        .files
        .iter()
        .map(|m| {
            if *m == Made::Drawings {
                drawings.len()
            } else {
                1
            }
        })
        .sum();
    let job = session.job().clone();
    let stage = job.begin(ryu_session::job::Phase::Package, "files", count);
    let (mut files, mut failures, mut found) = (Vec::new(), Vec::new(), Vec::new());
    // STEP's header time: the revision's commit's, as a release package
    // has it, else the epoch, so the same files package to the same bytes
    // (export would stamp the working files with the clock).
    let time_stamp = match rev.commit.as_deref() {
        Some(c) => crate::export::utc(crate::git::repo(session.root())?.commit_time(c)?),
        None => crate::export::utc(0),
    };
    let export = |format: &str, schema: Option<&str>, notes: Option<bool>| crate::export::Ask {
        part: part.to_string(),
        rev: at.clone(),
        format: Some(format.into()),
        schema: schema.map(str::to_owned),
        unit: Some("mm".into()),
        time_stamp: (format == "step").then(|| time_stamp.clone()),
        notes,
        ..Default::default()
    };
    for m in process.files {
        match m {
            Made::Step | Made::FlatDxf | Made::Stl => {
                let (name, ask) = match m {
                    Made::Step => (format!("{stem}.step"), export("step", Some("ap214"), None)),
                    Made::FlatDxf => (format!("{stem}-flat.dxf"), export("dxf", None, Some(true))),
                    _ => (format!("{stem}.stl"), export("stl", None, None)),
                };
                stage.step(|| name.clone())?;
                let r = crate::export::export_stamped(session, ask, version);
                crate::package::keep(name, r, &mut files, &mut failures, &mut found);
            }
            Made::Drawings => {
                for d in &drawings {
                    let name = format!("drawings/{d}.pdf");
                    stage.step(|| name.clone())?;
                    let (_, s) = session.at(at.as_deref())?;
                    let r = crate::drawing::request::export(
                        s,
                        part.as_str(),
                        d.as_str(),
                        None,
                        Some("pdf"),
                        None,
                        None,
                    );
                    crate::package::keep(name, r, &mut files, &mut failures, &mut found);
                }
            }
        }
    }
    if !failures.is_empty() {
        return Err(Error::new(
            Code::PackageFailed,
            format!(
                "{part} {} can't be packaged for {}: {} file{} failed (nothing was written)",
                rev.name(),
                service.name,
                failures.len(),
                if failures.len() == 1 { "" } else { "s" }
            ),
        )
        .with("part", &part)
        .with("label", rev.name())
        .with("failures", failures));
    }
    warnings.extend(found);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut all = vec![(
        "summary.json".to_owned(),
        crate::doc::canonical::to_string(&summary).into_bytes(),
    )];
    all.push(("summary.txt".to_owned(), text(&summary).into_bytes()));
    all.extend(files);
    Ok(Built {
        file_name: format!(
            "{stem}-{}-{}.zip",
            crate::package::file_safe(rev.name()),
            service.name
        ),
        summary,
        files: all,
        warnings,
    })
}

/// A number as a person reads it: no trailing `.0`.
fn num(v: &Value) -> String {
    match v.as_f64() {
        Some(x) if x.fract() == 0.0 && x.abs() < 1e15 => format!("{}", x as i64),
        Some(x) => format!("{x}"),
        None => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
    }
}

/// ` (within 1.2 mm^3)`: the bound of a volume or a mass `q`, in the unit
/// its text `shown` is in, when it is over a thousandth of the value: a
/// reader would else take every digit as right.
fn within(q: &Value, shown: &str) -> String {
    let of = |k: [&str; 2]| k.iter().find_map(|k| q[*k].as_f64());
    let (Some(v), Some(b)) = (of(["m3", "kg"]), of(["bound_m3", "bound_kg"])) else {
        return String::new();
    };
    match shown.split_once(' ') {
        Some((n, unit)) if b > 1e-3 * v.abs() => {
            let n: f64 = n.parse().unwrap_or(f64::NAN);
            let b: f64 = format!("{:.1e}", n.abs() * (b / v.abs()))
                .parse()
                .unwrap_or(f64::NAN);
            format!(" (within {} {unit})", crate::measure::number(b))
        }
        _ => String::new(),
    }
}

/// `summary.txt`: the summary one line a field, for a person pasting it
/// into an order form. Fields the part doesn't have are left out.
pub fn text(s: &Value) -> String {
    let mut out = String::new();
    let mut line = |k: &str, v: String| {
        out.push_str(k);
        out.push_str(": ");
        out.push_str(&v);
        out.push('\n');
    };
    for k in ["service", "process", "method", "quantity", "number", "name"] {
        if !s[k].is_null() {
            line(k, num(&s[k]));
        }
    }
    let r = &s["revision"];
    let commit = r["commit"]
        .as_str()
        .map_or("none".to_owned(), |c| c.chars().take(12).collect());
    line(
        "revision",
        format!(
            "{} (commit {commit}, content {})",
            num(&r["label"]),
            num(&r["content"])
        ),
    );
    for k in ["material", "finish", "colour", "note"] {
        if let Some(v) = s[k].as_str() {
            line(k, v.to_owned());
        }
    }
    let joined = |a: &Value| -> String {
        a.as_array().map_or(String::new(), |a| {
            a.iter().map(num).collect::<Vec<_>>().join(" x ")
        })
    };
    if s["box"].is_object() {
        line("box", format!("{} mm", joined(&s["box"]["size_mm"])));
    }
    for k in ["volume", "mass"] {
        if let Some(v) = s[k]["value"].as_str() {
            line(k, format!("{v}{}", within(&s[k], v)));
        }
    }
    let sh = &s["sheet"];
    if sh.is_object() {
        line("thickness", format!("{} mm", num(&sh["thickness_mm"])));
        let bends: Vec<String> = sh["bends"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| format!("R{} mm {} deg", num(&b["radius_mm"]), num(&b["angle_deg"])))
            .collect();
        line(
            "bends",
            format!("{} ({})", num(&sh["bend_count"]), bends.join(", ")),
        );
        let f = &sh["flat_box_mm"];
        let size = |k: usize| f[1][k].as_f64().unwrap_or(0.0) - f[0][k].as_f64().unwrap_or(0.0);
        line(
            "flat",
            format!(
                "{} x {} mm",
                num(&json!(mm(size(0) * 1e-3))),
                num(&json!(mm(size(1) * 1e-3)))
            ),
        );
    }
    let counted = |a: &Value, key: &str| -> String {
        let items: Vec<String> = a
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| format!("{} x {}", num(&x["count"]), num(&x[key])))
            .collect();
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(", ")
        }
    };
    line("threads", counted(&s["threads"], "spec"));
    line("fits", counted(&s["fits"], "spec"));
    if s["inserts"].is_array() {
        line("inserts", counted(&s["inserts"], "mpn"));
    }
    out
}

/// The answer describing `b`.
fn described(b: &Built) -> Value {
    let mut v = json!({
        "schema": 1,
        "part": b.summary["part"],
        "service": b.summary["service"],
        "process": b.summary["process"],
        "revision": b.summary["revision"],
        "file_name": b.file_name,
        "files": b.files.iter().map(|(p, d)| json!({
            "path": p, "size": d.len(), "blake3": blake3::hash(d).to_hex().to_string(),
        })).collect::<Vec<_>>(),
        "summary": b.summary,
    });
    if !b.warnings.is_empty() {
        v["warnings"] = json!(b.warnings);
    }
    v
}

/// `manufacture.package`: builds the package and writes it, to `out` (a
/// zip, or a folder), into `into` under its own name, or following the
/// answer. Never a folder inside the project.
pub fn package(session: &mut Session, ask: Ask) -> Result<crate::proto::Answer> {
    package_stamped(session, ask, env!("CARGO_PKG_VERSION"))
}

/// [`package`], `version` naming ryucad where STL's header does.
pub fn package_stamped(
    session: &mut Session,
    ask: Ask,
    version: &str,
) -> Result<crate::proto::Answer> {
    use crate::proto::Answer;
    if ask.out.is_some() && ask.into.is_some() {
        return Err(Error::new(Code::Usage, "give out or into, not both"));
    }
    let b = build(session, &ask, version)?;
    let result = described(&b);
    let job = session.job().clone();
    let root = session.root().to_owned();
    let target = match (&ask.out, &ask.into) {
        (Some(o), None) => Some(o.clone()),
        (None, Some(i)) => Some(format!(
            "{}/{}",
            i.trim_end_matches(['/', '\\']),
            b.file_name
        )),
        _ => None,
    };
    let folder = ask
        .out
        .as_deref()
        .is_some_and(|o| o.ends_with('/') || o.ends_with('\\') || std::path::Path::new(o).is_dir());
    match target {
        Some(o) if folder => {
            let dir = crate::export::out_path(o.trim_end_matches(['/', '\\']), &root)?;
            crate::package::refuse_inside(&dir, &root)?;
            job.check()?;
            job.writing();
            for (p, d) in &b.files {
                let at = dir.join(p);
                if let Some(parent) = at.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
                }
                // no session: a package's --out folder, never in the project (refused above)
                crate::doc::source::write_atomic(&at, d)?;
            }
            let mut result = result;
            result["out"] = json!(dir);
            Ok(Answer::json(result))
        }
        Some(o) => {
            let out = crate::export::out_path(&o, &root)?;
            let zip = b.zip()?;
            crate::export::deliver(&job, result, Some(&out), "application/zip", |w| {
                w.write_all(&zip)
            })
        }
        None => Ok(Answer::bytes(result, "application/zip", b.zip()?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_services_take_their_processes_and_name_their_files() {
        let cnc = service("jlccnc").unwrap();
        assert_eq!(
            cnc.processes.iter().map(|p| p.name).collect::<Vec<_>>(),
            ["cnc", "sheet_metal"]
        );
        let print = service("jlc3dp").unwrap();
        assert_eq!(
            print.processes.iter().map(|p| p.name).collect::<Vec<_>>(),
            ["print"]
        );
        assert_eq!(
            cnc.process("sheet_metal").unwrap().files,
            [Made::Step, Made::Drawings, Made::FlatDxf]
        );
        assert_eq!(
            print.process("print").unwrap().files,
            [Made::Step, Made::Stl]
        );
        let e = service("pcbway").unwrap_err();
        assert_eq!(
            (e.code, &e.details["known"]),
            (Code::InvalidParam, &json!(["jlccnc", "jlc3dp"]))
        );
        let e = print.process("cnc").unwrap_err();
        assert_eq!(
            (e.code, &e.details["known"]),
            (Code::InvalidParam, &json!(["print"]))
        );
    }

    #[test]
    fn the_process_is_asked_then_filed_then_a_sheet_then_the_first() {
        let cnc = service("jlccnc").unwrap();
        let filed = |p: &str| {
            let mut f = ManufactureFile::default();
            f.set("process", Some(p.into())).unwrap();
            f
        };
        let none = ManufactureFile::default();
        let sheet: std::result::Result<bool, Error> = Ok(true);
        let flat: std::result::Result<bool, Error> = Ok(false);
        let plain: std::result::Result<bool, Error> =
            Err(Error::new(Code::SheetMetalFailed, "no").with("reason", "not_sheet"));
        let pick =
            |asked: Option<&str>, f: &ManufactureFile, s: &std::result::Result<bool, Error>| {
                choose(cnc, "p", asked, f, s).map(|p| p.name)
            };
        assert_eq!(
            pick(Some("cnc"), &filed("sheet_metal"), &sheet).unwrap(),
            "cnc"
        );
        assert_eq!(pick(None, &filed("cnc"), &sheet).unwrap(), "cnc");
        assert_eq!(pick(None, &none, &sheet).unwrap(), "sheet_metal");
        assert_eq!(pick(None, &none, &plain).unwrap(), "cnc");
        // A flat sheet defaults to the first, but takes sheet_metal asked
        // or filed: a laser-cut plate.
        assert_eq!(pick(None, &none, &flat).unwrap(), "cnc");
        assert_eq!(
            pick(Some("sheet_metal"), &none, &flat).unwrap(),
            "sheet_metal"
        );
        assert_eq!(
            pick(None, &filed("sheet_metal"), &flat).unwrap(),
            "sheet_metal"
        );
        let e = pick(Some("sheet_metal"), &none, &plain).unwrap_err();
        assert_eq!(
            (e.code, &e.details["reason"]),
            (Code::ManufactureNotSheet, &json!("not_sheet"))
        );
        // A filed process the service doesn't take is refused as asked.
        let e = choose(service("jlc3dp").unwrap(), "p", None, &filed("cnc"), &sheet).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn a_bound_over_a_thousandth_is_said_in_the_values_unit() {
        let q = |bound: f64| json!({"value": "4380 mm^3", "m3": 4.38e-6, "bound_m3": bound});
        assert_eq!(within(&q(1e-9), "4380 mm^3"), "");
        assert_eq!(within(&q(1.234e-7), "4380 mm^3"), " (within 120 mm^3)");
        let kg = json!({"value": "0.5 kg", "kg": 0.5, "bound_kg": 0.02});
        assert_eq!(within(&kg, "0.5 kg"), " (within 0.02 kg)");
        assert_eq!(within(&json!({"m3": 1e-6, "exact": true}), "1000 mm^3"), "");
    }

    #[test]
    fn summary_txt_is_one_line_a_field() {
        let s = json!({
            "kind": SUMMARY_KIND, "format": 1, "service": "jlccnc", "process": "sheet_metal",
            "part": "bracket", "number": "200-0001", "name": "Bracket", "quantity": 4,
            "revision": {"label": "A", "commit": "0123456789abcdef", "content": "fedcba", "released": true},
            "material": "Aluminum 5052-H32", "finish": "bead blast",
            "box": {"min_mm": [0.0, 0.0, 0.0], "max_mm": [61.5, 40.0, 21.5], "size_mm": [61.5, 40.0, 21.5]},
            "volume": {"value": "4380 mm³", "m3": 4.38e-6, "exact": true},
            "mass": {"value": "11.8 g", "kg": 0.0118, "bound_kg": 1e-6},
            "sheet": {"thickness_mm": 1.5, "bend_count": 1, "flat_box_mm": [[0.0, 0.0], [80.2, 40.0]],
                      "bends": [{"bend": "b1", "radius_mm": 1.0, "angle_deg": 90.0}]},
            "threads": [], "fits": [{"spec": "DIA 6 H7 THRU", "count": 1}],
            "inserts": [{"mpn": "EMJM-S1-M3-1.5", "part": "nut", "count": 2}],
        });
        assert_eq!(
            text(&s),
            "service: jlccnc\n\
             process: sheet_metal\n\
             quantity: 4\n\
             number: 200-0001\n\
             name: Bracket\n\
             revision: A (commit 0123456789ab, content fedcba)\n\
             material: Aluminum 5052-H32\n\
             finish: bead blast\n\
             box: 61.5 x 40 x 21.5 mm\n\
             volume: 4380 mm³\n\
             mass: 11.8 g\n\
             thickness: 1.5 mm\n\
             bends: 1 (R1 mm 90 deg)\n\
             flat: 80.2 x 40 mm\n\
             threads: none\n\
             fits: 1 x DIA 6 H7 THRU\n\
             inserts: 2 x EMJM-S1-M3-1.5\n"
        );
    }
}
