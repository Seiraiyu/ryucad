//! The design import's requests: `import.design`, `import.list`,
//! `import.show` and `import.forget`.

use super::model::{Import, SourceKind};
use super::record::{self, Layout, Options, Record};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::project::Project;
use crate::server::check_revision;
use crate::session::Session;
use crate::write::{Writes, commit};
use ryu_session::job::{Job, Phase};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

/// What `import.design` is asked.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// A project file, a schematic or a board, or a folder holding one
    /// project (absolute).
    pub path: PathBuf,
    pub format: Option<String>,
    pub name: Option<String>,
    pub layout: Layout,
    /// The design's ID, and the board's, in place of the derived ones.
    pub design: Option<String>,
    pub board: Option<String>,
    /// An EDIF design's IPC-2581 board (absolute).
    pub pcb: Option<PathBuf>,
    pub dry_run: bool,
}

/// A reader: the source at a path into the model, and every file it read.
pub type Reader = fn(&Path, &Job) -> Result<(Import, Vec<PathBuf>)>;

/// The extensions each format's files take, matched case-free.
const KICAD: [&str; 3] = ["kicad_pro", "kicad_sch", "kicad_pcb"];
const ALTIUM: [&str; 3] = ["prjpcb", "schdoc", "pcbdoc"];
const IPC2581: [&str; 2] = ["xml", "cvg"];
const EDIF: [&str; 4] = ["edf", "edn", "edif", "edo"];

/// The format a file's extension says, case-free; an `.xml` or `.cvg`
/// file is IPC-2581 when its root element says so.
fn kind_of(path: &Path) -> Option<SourceKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if KICAD.contains(&ext.as_str()) {
        Some(SourceKind::Kicad)
    } else if ALTIUM.contains(&ext.as_str()) {
        Some(SourceKind::Altium)
    } else if IPC2581.contains(&ext.as_str()) && is_ipc2581(path) {
        Some(SourceKind::Ipc2581)
    } else if EDIF.contains(&ext.as_str()) && is_edif(path) {
        Some(SourceKind::Edif)
    } else {
        None
    }
}

/// Whether a file's first form, in its first 4 KiB, is headed `edif`
/// (case-free, as EDIF's keywords are).
fn is_edif(path: &Path) -> bool {
    use std::io::Read;
    let mut head = Vec::with_capacity(4096);
    if std::fs::File::open(path)
        .and_then(|f| f.take(4096).read_to_end(&mut head))
        .is_err()
    {
        return false;
    }
    let text = String::from_utf8_lossy(&head);
    let rest = text.trim_start_matches('\u{feff}').trim_start();
    let Some(r) = rest.strip_prefix('(') else {
        return false;
    };
    let word: String = r
        .trim_start()
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '(' && *c != ')')
        .collect();
    word.eq_ignore_ascii_case("edif")
}

/// Whether the first element in a file's first 4 KiB, past its byte-order
/// mark, declaration, comments and doctype, is `IPC-2581` (with or
/// without a prefix).
fn is_ipc2581(path: &Path) -> bool {
    use std::io::Read;
    let mut head = Vec::with_capacity(4096);
    let read = std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut head));
    if read.is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&head);
    let mut rest = text.trim_start_matches('\u{feff}');
    loop {
        rest = rest.trim_start();
        let skip = if rest.starts_with("<?") {
            rest.find("?>").map(|i| i + 2)
        } else if rest.starts_with("<!--") {
            rest.find("-->").map(|i| i + 3)
        } else if rest.starts_with("<!") {
            rest.find('>').map(|i| i + 1)
        } else {
            break;
        };
        match skip {
            Some(i) => rest = &rest[i..],
            None => return false,
        }
    }
    let Some(tag) = rest.strip_prefix('<') else {
        return false;
    };
    let name: String = tag
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
        .collect();
    name.rsplit(':').next() == Some("IPC-2581")
}

/// The format's name in `--format` and messages.
fn format_name(k: SourceKind) -> &'static str {
    match k {
        SourceKind::Kicad => "kicad",
        SourceKind::Altium => "altium",
        SourceKind::Ipc2581 => "ipc2581",
        SourceKind::Edif => "edif",
    }
}

/// The source's format and the file to read: `path` itself, or the one
/// project file a folder holds.
fn format_of(ask: &Ask) -> Result<(SourceKind, PathBuf)> {
    let unsupported = |ext: &str, msg: String| {
        Error::new(Code::ImportUnsupported, msg)
            .with("extension", ext)
            .with("format", ask.format.clone().unwrap_or_default())
    };
    let path = if ask.path.is_dir() {
        let mut pros: Vec<PathBuf> = std::fs::read_dir(&ask.path)
            .map_err(|e| Error::io(&ask.path, &e))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x == "kicad_pro" || x.eq_ignore_ascii_case("prjpcb"))
            })
            .collect();
        pros.sort();
        match pros.len() {
            1 => pros.remove(0),
            0 => {
                return Err(unsupported(
                    "",
                    format!(
                        "{} holds no project ryueda imports (a .kicad_pro or a .PrjPcb)",
                        ask.path.display()
                    ),
                ));
            }
            _ => {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "{} holds {} projects: name one",
                        ask.path.display(),
                        pros.len()
                    ),
                )
                .with("param", "path"));
            }
        }
    } else {
        ask.path.clone()
    };
    if !path.is_file() {
        return Err(
            Error::new(Code::NotFound, format!("{} isn't there", path.display()))
                .with("path", path.to_string_lossy()),
        );
    }
    let ext = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_owned();
    let found = kind_of(&path);
    match (found, ask.format.as_deref()) {
        (Some(k), None | Some("auto")) => Ok((k, path)),
        (Some(k), Some(f)) if f == format_name(k) => Ok((k, path)),
        (Some(k), Some(f)) => Err(unsupported(
            &ext,
            format!(
                "{} is {} file, not {f}",
                path.display(),
                match k {
                    SourceKind::Kicad => "a KiCad",
                    SourceKind::Altium => "an Altium",
                    SourceKind::Ipc2581 => "an IPC-2581",
                    SourceKind::Edif => "an EDIF",
                }
            ),
        )),
        (None, _) if IPC2581.contains(&ext.to_ascii_lowercase().as_str()) => Err(unsupported(
            &ext,
            format!(
                "{} is no IPC-2581 file: its root element isn't IPC-2581",
                path.display()
            ),
        )
        .with("reason", "not_ipc2581")),
        (None, _) => Err(unsupported(
            &ext,
            format!(
                "ryueda doesn't import .{ext} files yet: KiCad projects (.kicad_pro, .kicad_sch, .kicad_pcb), Altium projects (.PrjPcb, .SchDoc, .PcbDoc), IPC-2581 boards (.xml, .cvg) and EDIF designs (.edf)"
            ),
        )),
    }
}

/// `path` relative to `root`, with `..` where it lies outside it, `/`
/// between parts; absolute where no relative path exists (another
/// drive).
pub fn relative(root: &Path, path: &Path) -> String {
    use std::path::Component;
    let root: Vec<Component> = root.components().collect();
    let path_c: Vec<Component> = path.components().collect();
    let common = root.iter().zip(&path_c).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return path.to_string_lossy().replace('\\', "/");
    }
    let mut parts: Vec<String> =
        std::iter::repeat_n("..".to_owned(), root.len() - common).collect();
    parts.extend(
        path_c[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Each file read, by its path relative to the project at `root` (as
/// [`relative`] gives it), and its BLAKE3.
fn hashes_of(root: &Path, read: &[PathBuf]) -> Result<BTreeMap<String, String>> {
    let canon =
        |p: &Path| crate::source::plain(p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
    let root = canon(root);
    let mut files = BTreeMap::new();
    for f in read {
        let bytes = std::fs::read(f).map_err(|e| Error::io(f, &e))?;
        files.insert(relative(&root, &canon(f)), hash(&bytes));
    }
    Ok(files)
}

/// `import.design` with the reader given: reads, plans, records and
/// writes in one logged change (nothing with `dry_run`).
pub fn design_with(
    session: &mut Session,
    ask: &Ask,
    expected: Option<&str>,
    job: &Job,
    read: Reader,
) -> Result<Value> {
    check_revision("the project", &session.project().revision, expected)?;
    let (kind, path) = format_of(ask)?;
    let stem = path
        .file_stem()
        .and_then(|x| x.to_str())
        .unwrap_or("import");
    let name = match &ask.name {
        Some(n) => Id::parse(n, "import")?,
        None => Id::parse(&crate::name::readable(stem), "import")
            .map_err(|e| e.with("hint", "name the import with --name"))?,
    };
    let rec_path = record::path_of(&name);
    if session.project().imports.contains_key(&name) {
        return Err(Error::new(
            Code::ImportExists,
            format!("there is an import {name} already: `import forget {name}` it first, or name this one with --name"),
        )
        .with("name", name.as_str())
        .with("path", &rec_path));
    }
    if ask.pcb.is_some() && kind != SourceKind::Edif {
        return Err(Error::new(
            Code::InvalidParam,
            "--pcb names an EDIF design's board; this source isn't EDIF",
        )
        .with("param", "pcb"));
    }
    job.check()?;
    let (model, read_files) = {
        let _s = crate::profile::stage("import.read");
        match &ask.pcb {
            Some(pcb) => crate::edif::read_with_board(&path, pcb, job)?,
            None => read(&path, job)?,
        }
    };
    let pcb = match &ask.pcb {
        Some(p) => {
            let canon = |p: &Path| {
                crate::source::plain(p.canonicalize().unwrap_or_else(|_| p.to_path_buf()))
            };
            Some(relative(&canon(session.root()), &canon(p)))
        }
        None => None,
    };
    let opts = Options {
        layout: ask.layout,
        design: ask.design.clone(),
        board: ask.board.clone(),
        pcb,
        scope: model.scope.clone(),
    };
    // A cancel is taken between every phase before the write (#2113):
    // the plan, via-in-pad and findings can outlast the read.
    job.check()?;
    // Planned as if what an import stopped before its record left (#2954)
    // weren't there, its waivers too, then held to what is.
    let own = super::write::own(session, &name, &model, &opts)?;
    let plan_over = |session: &mut Session, base: &crate::write::Writes| {
        let mut planned = {
            let _s = crate::profile::stage("import.plan");
            super::write::plan_over(session, &name, &model, &opts, base)?
        };
        job.check()?;
        let built = {
            let _s = crate::profile::stage("import.via_in_pad");
            super::carried::via_in_pad(session, &name, &model, &opts, &mut planned)?
        };
        Ok::<_, Error>((planned, built))
    };
    let (mut planned, built) = plan_over(session, &own)?;
    let already = match super::write::resumed(session, &mut planned) {
        Ok(n) => n,
        Err(mut differ) => {
            if let Some(base) = super::write::with_library(&own, &planned)
                && let Ok((mut over, _)) = plan_over(session, &base)
                && let Err(fewer) = super::write::resumed(session, &mut over)
                // More, and the library's file was there before the import.
                && fewer.len() <= differ.len()
            {
                differ = fewer;
            }
            return Err(super::write::not_own(session, &name, &model, &opts, differ));
        }
    };
    let root = session.root().to_path_buf();
    if let Some(text) = super::write::models_line(
        session
            .files()
            .get(crate::project::ATTRIBUTES)
            .and_then(|b| std::str::from_utf8(b).ok()),
        &planned,
    ) {
        planned
            .writes
            .0
            .push((crate::project::ATTRIBUTES.to_owned(), Some(text)));
    }
    let files = hashes_of(&root, &read_files)?;
    let mut written = std::collections::BTreeMap::new();
    for (p, t) in &planned.writes.0 {
        if let Some(t) = t {
            written.insert(p.clone(), hash(t.as_bytes()));
        }
    }
    for (p, b) in &planned.blobs {
        written.insert(p.clone(), hash(b));
    }
    job.check()?;
    let findings = {
        let _s = crate::profile::stage("import.findings");
        super::carried::of_planned(session, &name, &model, &opts, &planned, built)?
    };
    job.check()?;
    let (findings, footprints, rounded) = super::carried::recorded(findings);
    let rec = Record {
        findings,
        footprints,
        texts: super::areas::fates(&planned.texts),
        rounded,
        source: model.kind,
        files,
        options: opts,
        ryueda: env!("CARGO_PKG_VERSION").to_owned(),
        written: written.clone(),
    };
    planned.writes.put(rec_path.clone(), &rec, record::KIND);
    let blobs: Vec<(String, Arc<[u8]>)> = planned.blobs.clone();
    // What the written files hold that the project warns of (stage 0's
    // `written_faults`): judged on the project as it will be.
    let after_faults = |p: &crate::project::Project| -> Vec<crate::fault::Fault> {
        p.faults()
            .into_iter()
            .filter(|f| {
                f.error
                    .details
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|x| written.contains_key(x))
            })
            .collect()
    };
    let faults = if ask.dry_run {
        let after = crate::write::marked(session, &mut planned.writes, &blobs)?;
        let added = crate::write::added_errors(&session.project().faults(), &after.faults());
        if !added.is_empty() {
            return Err(crate::write::refused(&format!("import {name}"), &added));
        }
        after_faults(&after)
    } else {
        job.writing();
        crate::write::commit_with(
            session,
            &format!("import design {name}"),
            planned.writes.clone(),
            blobs,
        )?;
        after_faults(session.project())
    };
    let design = model
        .design
        .as_ref()
        .map(|d| super::write::design_id(&name, &d.name, &rec.options))
        .transpose()?;
    let boards: Vec<Id> = model
        .boards
        .keys()
        .enumerate()
        .map(|(n, k)| super::write::board_id(&name, k, n, &rec.options))
        .collect::<Result<_>>()?;
    let tally = |k: &str| {
        let (added, reused) = planned.tally.get(k).cloned().unwrap_or_default();
        json!({"added": added, "reused": reused})
    };
    // The checks the source had turned off, by board (ryueda 16.J).
    let checks_off: BTreeMap<&Id, &Vec<String>> = boards
        .iter()
        .zip(model.boards.values())
        .filter(|(_, b)| !b.checks_off.is_empty())
        .map(|(id, b)| (id, &b.checks_off))
        .collect();
    let mut notes = model.clone();
    notes.notes.extend(planned.notes.iter().cloned());
    notes
        .notes
        .extend(super::areas::texts_said(&planned.texts, &BTreeMap::new()));
    let mut answer = json!({
        "name": name,
        "source": model.kind,
        "dry_run": ask.dry_run,
        "revision": session.project().revision,
        "design": design,
        "boards": boards,
        "checks_off": checks_off,
        "record": rec_path,
        "files": rec.files.keys().collect::<Vec<_>>(),
        "written": written.keys().collect::<Vec<_>>(),
        "library": {
            "symbols": tally("symbol"),
            "footprints": tally("footprint"),
            "components": tally("libcomp"),
            "models": {"added": planned.models.0, "reused": planned.models.1},
        },
        "notes": notes.notes_json(),
        "faults": crate::fault::list(&faults),
    });
    // A stopped import picked up (#2954): its files that were there.
    if already > 0 {
        answer["resumed"] = json!({"already_there": already});
    }
    Ok(answer)
}

/// `import.design`: the reader its format's.
pub fn design(
    session: &mut Session,
    ask: &Ask,
    expected: Option<&str>,
    job: &Job,
) -> Result<Value> {
    design_with(session, ask, expected, job, read_any)
}

/// What `import.update` is asked.
#[derive(Clone, Debug, Default)]
pub struct UpdateAsk {
    pub name: String,
    pub take: super::update::Take,
    pub dry_run: bool,
}

/// The source read again and planned over the import's baseline: the
/// model, each file read with its hash, and the plan (the baseline's
/// deletes first in its writes).
pub(crate) struct Again {
    pub model: Import,
    pub files: BTreeMap<String, String>,
    pub planned: super::write::Planned,
}

/// Import `id`'s source read again from its record's entry, and planned
/// over its baseline.
pub(crate) fn again(
    session: &Session,
    id: &Id,
    r: &Record,
    job: &Job,
    read: Reader,
) -> Result<Again> {
    let entry = r.entry().ok_or_else(|| {
        Error::new(
            Code::ImportUnsupported,
            format!("import {id} records no project, schematic or board ryueda reads"),
        )
        .with("name", id.as_str())
    })?;
    let path = session.root().join(entry);
    if !path.is_file() {
        return Err(Error::new(
            Code::NotFound,
            format!("import {id}'s source {entry} isn't there"),
        )
        .with("name", id.as_str())
        .with("path", entry));
    }
    job.check()?;
    let (model, read_files) = {
        let _s = crate::profile::stage("import.again.read");
        match &r.options.pcb {
            Some(pcb) => crate::edif::read_with_board(&path, &session.root().join(pcb), job)?,
            None => read(&path, job)?,
        }
    };
    job.check()?;
    let base = super::write::baseline(r);
    let planned = {
        let _s = crate::profile::stage("import.again.plan");
        super::write::plan_over(session, id, &model, &r.options, &base)?
    };
    let files = hashes_of(session.root(), &read_files)?;
    Ok(Again {
        model,
        files,
        planned,
    })
}

/// `import.update` with the reader given: the source again, three ways per
/// file (`import::update`), one logged change with the new record; nothing
/// written when nothing moved.
pub fn update_with(
    session: &mut Session,
    ask: &UpdateAsk,
    expected: Option<&str>,
    job: &Job,
    read: Reader,
) -> Result<Value> {
    use super::update::{Outcome, outcome_checked};
    check_revision("the project", &session.project().revision, expected)?;
    let (id, r) = {
        let (id, r) = find(session.project(), &ask.name)?;
        (id, r.clone())
    };
    let Again {
        model,
        files,
        mut planned,
    } = {
        let _s = crate::profile::stage("import.again");
        again(session, &id, &r, job, read)?
    };
    job.check()?;
    // The same waivers the import wrote (ryueda 23.C), before the source's
    // files are compared with ours.
    let built = {
        let _s = crate::profile::stage("import.via_in_pad");
        super::carried::via_in_pad(session, &id, &model, &r.options, &mut planned)?
    };
    let compare = crate::profile::stage("import.compare");
    let attrs = crate::project::ATTRIBUTES;
    // What the source plans now: texts (the baseline's deletes dropped),
    // and models' bytes apart. `.gitattributes` isn't the import's to
    // three-way: its models line is added when missing, as 11.A adds it.
    let blob_paths: std::collections::BTreeSet<&String> =
        planned.blobs.iter().map(|(p, _)| p).collect();
    let src: BTreeMap<String, Option<String>> = super::write::final_state(&planned.writes)
        .into_iter()
        .filter(|(p, t)| t.is_some() && p != attrs)
        .collect();
    let rec_text: BTreeMap<String, String> = r
        .written
        .iter()
        .filter(|(p, _)| *p != attrs && !blob_paths.contains(p))
        .map(|(p, h)| (p.clone(), h.clone()))
        .collect();
    let held = session.files();
    let now_of = |p: &str| held.get(p).map(|b| super::update::hash_held(p, b));
    let now: BTreeMap<String, String> = rec_text
        .keys()
        .chain(src.keys())
        .chain(blob_paths.iter().copied())
        .filter_map(|p| Some((p.clone(), now_of(p)?)))
        .collect();
    // A sheet laid out by the engine over the import's seed (first shown
    // or edited: ryueda 11.B's seeds) isn't an edit of ours: a layout file
    // with no lasting instructions and no part held in place is taken as
    // untouched, so the source's new seed replaces it rather than meeting
    // it as a conflict.
    let mut now = now;
    for (bid, b) in &session.project().conn.blocks {
        let path = crate::schem::layout_path(bid);
        let (Some(rh), Some(Ok(l))) = (rec_text.get(&path), &b.layout) else {
            continue;
        };
        if l.instructions.is_empty() && l.placed.values().all(|p| !p.held) {
            now.insert(path, rh.clone());
        }
    }
    let mut outcome = outcome_checked(&rec_text, &now, &src, &ask.take)?;
    leave_out_areas(session, &planned, &rec_text, &ask.take, &mut outcome)?;
    let Outcome {
        writes,
        mut added,
        mut changed,
        deleted,
        mut kept,
        conflicts,
        mut written,
    } = outcome;
    // Models: written where new or ours untouched, by their bytes.
    let mut blobs = Vec::new();
    for (p, b) in &planned.blobs {
        let sh = hash(b);
        written.insert(p.clone(), sh.clone());
        let n = now.get(p);
        if n == Some(&sh) {
            continue;
        }
        match (r.written.get(p), n) {
            (None, None) => {
                added.push(p.clone());
                blobs.push((p.clone(), b.clone()));
            }
            (Some(rh), Some(nh)) if rh == nh => {
                changed.push(p.clone());
                blobs.push((p.clone(), b.clone()));
            }
            (None, Some(_)) => {
                return Err(Error::new(
                    Code::ImportIdTaken,
                    format!("{p} exists and isn't this import's: the source would write it"),
                )
                .with("path", p.as_str()));
            }
            _ => kept.push(p.clone()),
        }
    }
    if let Some(h) = r.written.get(attrs) {
        written.insert(attrs.to_owned(), h.clone());
    }
    let mut w = Writes(writes);
    if let Some(text) = super::write::models_line(
        held.get(attrs).and_then(|b| std::str::from_utf8(b).ok()),
        &planned,
    ) {
        w.0.push((attrs.to_owned(), Some(text)));
    }
    drop(compare);
    job.check()?;
    // ryueda 23.E (#1686): the source planned what the record says it
    // wrote, layouts aside (no check reads them), so the boards are as the
    // record judged them: its findings are kept, unless another ryueda
    // judged them. Up to 0.4.0 a record could hold the user's own findings
    // (#2334), and an update by this one judges them again, once.
    let findings = if let Some(f) = r.findings.as_ref().filter(|_| {
        r.ryueda == env!("CARGO_PKG_VERSION")
            && as_recorded(&src, &rec_text, &planned.blobs, &r.written)
    }) {
        Some(super::carried::kept(
            session,
            f,
            r.footprints.as_ref(),
            &r.rounded,
            &planned,
        )?)
    } else {
        let _s = crate::profile::stage("import.findings");
        super::carried::of_planned(session, &id, &model, &r.options, &planned, built)?
    };
    job.check()?;
    let (findings, footprints, rounded) = super::carried::recorded(findings);
    let rec = Record {
        findings,
        footprints,
        texts: super::areas::fates(&planned.texts),
        rounded,
        source: r.source,
        files,
        options: Options {
            scope: model.scope.clone(),
            ..r.options.clone()
        },
        ryueda: env!("CARGO_PKG_VERSION").to_owned(),
        written,
    };
    let moved = !w.0.is_empty() || !blobs.is_empty() || rec != r;
    // Judged again for another ryueda's record (#2334): said once, since
    // the new record is this one's.
    let review = if r.ryueda == rec.ryueda {
        super::carried::NotSources::default()
    } else {
        super::carried::waived_not_sources(session.project(), &id, (&r, &rec), &planned, &w)?
    };
    let said = r.texts;
    let rec_path = record::path_of(&id);
    let written_paths: std::collections::BTreeSet<String> =
        w.0.iter()
            .map(|(p, _)| p.clone())
            .chain(blobs.iter().map(|(p, _)| p.clone()))
            .collect();
    let after_faults = |p: &Project| -> Vec<crate::fault::Fault> {
        p.faults()
            .into_iter()
            .filter(|f| {
                f.error
                    .details
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|x| written_paths.contains(x))
            })
            .collect()
    };
    let faults = if !moved {
        Vec::new()
    } else {
        {
            let _s = crate::profile::stage("import.record");
            w.put(rec_path.clone(), &rec, record::KIND);
        }
        if ask.dry_run {
            let after = crate::write::marked(session, &mut w, &blobs)?;
            let added_errors =
                crate::write::added_errors(&session.project().faults(), &after.faults());
            if !added_errors.is_empty() {
                let e = crate::write::refused(&format!("import update {id}"), &added_errors);
                return Err(over_kept(e, &id, &kept, &conflicts));
            }
            after_faults(&after)
        } else {
            job.writing();
            let _s = crate::profile::stage("import.commit");
            crate::write::commit_with(session, &format!("import update {id}"), w, blobs)
                .map_err(|e| over_kept(e, &id, &kept, &conflicts))?;
            after_faults(session.project())
        }
    };
    let mut notes = model;
    notes.notes.extend(planned.notes.iter().cloned());
    // Said once: an update repeats none its record holds (ryueda 27.C).
    notes
        .notes
        .extend(super::areas::texts_said(&planned.texts, &said));
    let mut answer = json!({
        "name": id,
        "dry_run": ask.dry_run,
        "revision": session.project().revision,
        "record": rec_path,
        "files": rec.files.keys().collect::<Vec<_>>(),
        "added": added,
        "changed": changed,
        "deleted": deleted,
        "kept": kept,
        "conflicts": crate::fault::list(&conflicts),
        "notes": notes.notes_json(),
        "faults": crate::fault::list(&faults),
    });
    if !review.kept.is_empty() {
        answer["waivers_to_review"] = json!(review.kept);
    }
    if !review.dropped.is_empty() {
        answer["waivers_dropped"] = json!(review.dropped);
    }
    Ok(answer)
}

/// Takes out of an update's writes the copper drawings new to its record
/// that don't belong in the project as it is now (`import::areas`), one
/// `import_conflict` a layer and reason, unless `--take source` covers
/// them. The next record lists them, so none is judged or said again.
fn leave_out_areas(
    session: &Session,
    planned: &super::write::Planned,
    rec: &BTreeMap<String, String>,
    take: &super::update::Take,
    o: &mut super::update::Outcome,
) -> Result<()> {
    use std::collections::BTreeSet;
    let folder = format!("/{}/", crate::board::file::DRAWINGS);
    let new: BTreeSet<&str> = o
        .added
        .iter()
        .map(String::as_str)
        .filter(|p| p.contains(&folder) && !rec.contains_key(*p))
        .collect();
    let copper = |t: &str| t.contains("\"copper.");
    let new: BTreeSet<&str> = o
        .writes
        .iter()
        .filter(|(p, t)| new.contains(p.as_str()) && t.as_deref().is_some_and(copper))
        .map(|(p, _)| p.as_str())
        .collect();
    if new.is_empty() {
        return Ok(());
    }
    let _s = crate::profile::stage("import.areas");
    let source = super::carried::source_view(session, &planned.writes, &planned.blobs)?;
    let without = Writes(
        o.writes
            .iter()
            .filter(|(p, _)| !new.contains(p.as_str()))
            .cloned()
            .collect(),
    );
    let here = crate::write::proposed_with(session, &without, &[])?;
    let out = super::areas::left_out(&source, &here, &new)?;
    let mut said: BTreeMap<(String, &str, bool), Vec<String>> = BTreeMap::new();
    for (p, (layer, why)) in out {
        let taken = take.covers(&p);
        if !taken {
            o.kept.push(p.clone());
        }
        said.entry((layer, why, taken)).or_default().push(p);
    }
    for ((layer, why, taken), paths) in said {
        let because = if why == super::areas::SHORT {
            "it would touch another net's copper here"
        } else {
            "the source's copper it joins was edited here"
        };
        o.conflicts.push(
            crate::fault::Fault::warning(
                Code::ImportConflict,
                format!(
                    "{} copper areas on {layer} the source has and this import never wrote: {because}; {}",
                    paths.len(),
                    if taken {
                        "the source's taken"
                    } else {
                        "left out (`--take source` with a path brings it in)"
                    }
                ),
            )
            .with("layer", layer)
            .with("reason", why)
            .with("count", paths.len())
            .with("taken", taken)
            .with("paths", paths),
        );
    }
    let gone: BTreeSet<&String> = o.kept.iter().collect();
    o.writes
        .retain(|(p, _)| rec.contains_key(p) || !gone.contains(p));
    o.added.retain(|p| rec.contains_key(p) || !gone.contains(p));
    Ok(())
}

/// An update's refusal `e`, saying which of the files kept as ours its
/// faults are in and the way past each (ryueda 25.C, #1396). One such file
/// needs what the source dropped (a component on nets it no longer has),
/// but any fault in a kept file comes here, so the text claims no cause. A
/// file both sides changed can take the source's version, by the command
/// given; one only edited here has none newer to take, and is edited. A
/// refusal in no kept file is as it was.
fn over_kept(e: Error, id: &Id, kept: &[String], conflicts: &[crate::fault::Fault]) -> Error {
    let at: std::collections::BTreeSet<&str> = e
        .details
        .get("faults")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f["details"]["path"].as_str())
        .collect();
    let taken: Vec<&str> = conflicts
        .iter()
        .filter(|c| c.error.details["taken"] == false)
        .filter_map(|c| c.error.details["path"].as_str())
        .filter(|p| at.contains(p))
        .collect();
    let edited: Vec<&str> = kept
        .iter()
        .map(String::as_str)
        .filter(|p| at.contains(p) && !taken.contains(p))
        .collect();
    let mut ways = Vec::new();
    if !taken.is_empty() {
        ways.push(format!(
            "`ryueda import update {id} --take source {}` takes the source's version",
            taken.join(" ")
        ));
    }
    if !edited.is_empty() {
        ways.push(format!(
            "edit {} to use what the source still has",
            edited.join(", ")
        ));
    }
    if ways.is_empty() {
        return e;
    }
    let files = [taken, edited].concat();
    let mut out = Error::new(
        e.code,
        format!(
            "{}; at fault are files edited here and kept ({}): {}",
            e.message,
            files.join(", "),
            ways.join("; ")
        ),
    );
    out.details = e.details;
    out.with("kept", &files).with("hint", ways.join("; "))
}

/// Whether the source plans every file as the record says it wrote it
/// (texts `src` against the record's `rec_text`, blobs against
/// `written`), the schematic layouts aside: the engine seeds them, and no
/// board's check reads them.
fn as_recorded(
    src: &BTreeMap<String, Option<String>>,
    rec_text: &BTreeMap<String, String>,
    blobs: &[(String, std::sync::Arc<[u8]>)],
    written: &BTreeMap<String, String>,
) -> bool {
    let layout = |p: &str| {
        p.starts_with(crate::conn::BLOCKS) && p.rsplit('/').next() == Some(crate::schem::LAYOUT)
    };
    src.iter()
        .filter(|(p, _)| !layout(p))
        .all(|(p, t)| t.as_deref().map(super::update::hash).as_ref() == rec_text.get(p))
        && rec_text
            .keys()
            .filter(|p| !layout(p))
            .all(|p| src.contains_key(p))
        && blobs.iter().all(|(p, b)| written.get(p) == Some(&hash(b)))
}

/// `import.update`: the reader its format's.
pub fn update(
    session: &mut Session,
    ask: &UpdateAsk,
    expected: Option<&str>,
    job: &Job,
) -> Result<Value> {
    update_with(session, ask, expected, job, read_any)
}

/// `import.check` with the reader given: the project against its source
/// as the reader sees it, built in memory over the import's baseline. The
/// same pins on the same nets, and no copper open or joined that the
/// source has whole; `check_failed` with the answer as `report` when they
/// differ.
pub fn check_with(session: &Session, name: &str, job: &Job, read: Reader) -> Result<Value> {
    use super::check::{copper_differs, netlist_differs, pins_of};
    let (id, r) = {
        let (id, r) = find(session.project(), name)?;
        (id, r.clone())
    };
    let Again { model, planned, .. } = again(session, &id, &r, job, read)?;
    let view = super::carried::source_view(session, &planned.writes, &planned.blobs)?;
    let now = session.project();
    let mut differs = Vec::new();
    if let Some(d) = &model.design {
        let design = super::write::design_id(&id, &d.name, &r.options)?;
        let src = pins_of(&crate::netlist::flatten(&view, &design)?);
        let here = match now.conn.designs.get(&design) {
            Some(_) => pins_of(&crate::netlist::flatten(now, &design)?),
            None => Default::default(),
        };
        differs = netlist_differs(&src, &here);
    }
    // What the reader found its sources disagree on (an EDIF design and
    // its board, ryueda 11.E): the same in the project as in the source,
    // so said here again.
    differs.extend(
        model
            .notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportNetlistDiffers)
            .map(|n| n.0.clone()),
    );
    let (mut opens, mut shorts) = (Vec::new(), Vec::new());
    // The codes each board has turned off now, whoever did (ryueda 16.J).
    let mut off: BTreeMap<Id, Vec<&String>> = BTreeMap::new();
    // Every board's findings now, for what the source carried (22.C).
    let mut here_all: Vec<crate::board::drc::Finding> = Vec::new();
    for (n, k) in model.boards.keys().enumerate() {
        let bid = super::write::board_id(&id, k, n, &r.options)?;
        let Some(sb) = view.boards.get(&bid) else {
            continue;
        };
        let Some(nb) = now.boards.get(&bid) else {
            opens.push(json!({"board": bid, "missing": true}));
            continue;
        };
        let rules = nb.rules.as_ref().and_then(|l| l.item.as_ref().ok());
        let codes: Vec<&String> = rules
            .into_iter()
            .flat_map(|r| &r.severity)
            .filter(|(_, l)| **l == crate::board::rules::Level::Off)
            .map(|(c, _)| c)
            .collect();
        if !codes.is_empty() {
            off.insert(bid.clone(), codes);
        }
        let src = crate::board::drc::check(&view, sb)?.findings;
        let here = crate::board::drc::check(now, nb)?.findings;
        let (o, s) = copper_differs(&src, &here);
        opens.extend(o);
        shorts.extend(s);
        here_all.extend(here);
    }
    let ok = differs.is_empty() && opens.is_empty() && shorts.is_empty();
    let mut answer = json!({
        "name": id,
        "ok": ok,
        "netlist": {"differs": crate::fault::list(&differs)},
        "copper": {"opens": opens, "shorts": shorts},
    });
    if !off.is_empty() {
        answer["off"] = json!(off);
    }
    // ryueda 22.C (#1552): the source's findings still carried, worse,
    // cleared, and the findings new since the import; `ok` doesn't judge
    // them (DRC does).
    if let Some(carried) = &r.findings {
        let mut parts = super::carried::PartsNow::new();
        for b in now.boards.values() {
            parts.extend(super::carried::parts_now(now, b));
        }
        let swapped = super::carried::swapped(carried, r.footprints.as_ref(), &parts, &here_all);
        super::carried::mark_with(carried, &swapped, &mut here_all);
        let ids = |pred: &dyn Fn(&crate::board::drc::Finding) -> bool| -> Vec<String> {
            let mut v: Vec<String> = here_all
                .iter()
                .filter(|f| pred(f))
                .map(|f| f.id.clone())
                .collect();
            v.sort();
            v.dedup();
            v
        };
        let present: std::collections::BTreeSet<&str> =
            here_all.iter().map(|f| f.id.as_str()).collect();
        let mut cleared: Vec<String> = carried
            .iter()
            .filter(|c| !present.contains(c.id.as_str()) || swapped.contains(&c.id))
            .map(|c| c.id.clone())
            .collect();
        cleared.sort();
        answer["findings"] = json!({
            "carried": ids(&|f| f.from_source == Some(true)),
            "worse": ids(&|f| f.from_source == Some(false)),
            "cleared": cleared,
            "new": ids(&|f| f.from_source.is_none() && f.code != Code::WaiverUnused),
        });
    }
    if !ok {
        return Err(Error::new(
            Code::CheckFailed,
            format!("import {id}: the project differs from its source"),
        )
        .with("report", answer));
    }
    Ok(answer)
}

/// `import.check`: the reader its format's.
pub fn check(session: &Session, name: Option<&str>, job: &Job) -> Result<Value> {
    let name = the_import(session, name)?;
    check_with(session, &name, job, read_any)
}

/// The import a request names, or, named by none, the project's one
/// (ryueda 11.F, round gate-altium-1: `import check` asked for the name
/// of the only import).
pub fn the_import(session: &Session, name: Option<&str>) -> Result<String> {
    if let Some(n) = name {
        return Ok(n.to_owned());
    }
    let names: Vec<String> = session
        .project()
        .imports
        .keys()
        .map(ToString::to_string)
        .collect();
    match names.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Error::new(
            Code::NotFound,
            "the project has no design import; `ryueda import design` makes one",
        )),
        many => Err(Error::new(
            Code::InvalidParam,
            format!(
                "the project has {} imports ({}): name one",
                many.len(),
                many.join(", ")
            ),
        )
        .with("param", "name")),
    }
}

/// The reader for a path's format.
fn read_any(path: &Path, job: &Job) -> Result<(Import, Vec<PathBuf>)> {
    job.phase(Phase::Import);
    match kind_of(path) {
        Some(SourceKind::Altium) => crate::altium::project::read(path, job),
        Some(SourceKind::Ipc2581) => crate::ipc2581::read(path, job),
        Some(SourceKind::Edif) => crate::edif::read(path, job),
        _ => crate::kicad::project::read_project(path, job),
    }
}

/// A source file's BLAKE3 now, if it reads.
fn now_hash(root: &Path, rel: &str) -> Option<String> {
    let path = root.join(rel);
    let bytes = std::fs::read(path).ok()?;
    Some(blake3::hash(&bytes).to_hex().to_string())
}

/// Each source file with its recorded and present hashes, and whether
/// any moved.
fn files_of(root: &Path, r: &Record) -> (Vec<Value>, bool) {
    let mut moved = false;
    let files = r
        .files
        .iter()
        .map(|(path, blake3)| {
            let now = now_hash(root, path);
            moved |= now.as_deref() != Some(blake3.as_str());
            json!({"path": path, "blake3": blake3, "now": now})
        })
        .collect();
    (files, moved)
}

fn known(p: &Project) -> Vec<String> {
    p.imports.keys().map(|k| k.to_string()).collect()
}

fn find<'a>(p: &'a Project, name: &str) -> Result<(Id, &'a Record)> {
    let not_found = || {
        Error::new(Code::ImportNotFound, format!("there is no import {name}"))
            .with("name", name)
            .with("known", known(p))
    };
    let id = Id::parse(name, "import").map_err(|_| not_found())?;
    let l = p.imports.get(&id).ok_or_else(not_found)?;
    let r = l.item.as_ref().map_err(|e| e.clone())?;
    Ok((id, r))
}

/// `import.list`: every import, whether its source moved.
pub fn list(session: &Session) -> Value {
    let p = session.project();
    let imports: Vec<Value> = p
        .imports
        .iter()
        .map(|(name, l)| match &l.item {
            Ok(r) => {
                let (_, moved) = files_of(session.root(), r);
                json!({"name": name, "source": r.source, "files": r.files.len(),
                       "written": r.written.len(), "moved": moved})
            }
            Err(e) => json!({"name": name, "error": e.code}),
        })
        .collect();
    json!({"imports": imports})
}

/// `import.show`: one import's record, each source file now; with
/// `check`, `check_failed` when the source moved.
pub fn show(session: &Session, name: Option<&str>, check: bool) -> Result<Value> {
    let name = &the_import(session, name)?;
    let p = session.project();
    let (id, r) = find(p, name)?;
    let (files, moved) = files_of(session.root(), r);
    let answer = json!({
        "name": id,
        "path": record::path_of(&id),
        "source": r.source,
        "options": r.options,
        "ryueda": r.ryueda,
        "files": files,
        "written": r.written.len(),
        "moved": moved,
    });
    if check && moved {
        return Err(Error::new(
            Code::CheckFailed,
            format!("import {id}'s source has moved since it was imported"),
        )
        .with("report", answer));
    }
    Ok(answer)
}

/// `import.forget`: the record deleted, the files it wrote kept.
pub fn forget(session: &mut Session, name: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let id = match find(p, name) {
        Ok((id, _)) => id,
        // A record that doesn't read can still be forgotten.
        Err(e) if e.code != Code::ImportNotFound => Id::parse(name, "import")?,
        Err(e) => return Err(e),
    };
    let mut w = Writes::default();
    let path = record::path_of(&id);
    w.delete(path.clone());
    commit(session, &format!("import forget {id}"), w)?;
    Ok(json!({"name": id, "deleted": path, "revision": session.project().revision}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::record::{KIND, Layout, Options, SourceKind};
    use ryu_session::job::Job;

    fn ask(path: &Path, format: Option<&str>) -> Ask {
        Ask {
            path: path.to_path_buf(),
            format: format.map(str::to_owned),
            name: None,
            layout: Layout::Keep,
            design: None,
            board: None,
            pcb: None,
            dry_run: false,
        }
    }

    #[test]
    fn edif_is_known_by_its_first_form() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("design.EDF");
        std::fs::write(&a, "  (EDIF X (edifVersion 2 0 0))").unwrap();
        assert_eq!(kind_of(&a), Some(SourceKind::Edif));
        let b = dir.path().join("other.edf");
        std::fs::write(&b, "(kicad_sch)").unwrap();
        assert_eq!(kind_of(&b), None);
        assert_eq!(format_name(SourceKind::Edif), "edif");
        assert_eq!(serde_json::to_value(SourceKind::Edif).unwrap(), "edif");
    }

    #[test]
    fn ipc2581_is_known_by_its_root_element() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("board.xml");
        std::fs::write(
            &a,
            "\u{feff}<?xml version=\"1.0\"?>\n<!-- x -->\n<IPC-2581 revision=\"C\" xmlns=\"http://webstds.ipc.org/2581\"/>",
        )
        .unwrap();
        assert_eq!(kind_of(&a), Some(SourceKind::Ipc2581));
        let z = dir.path().join("zuken.CVG");
        std::fs::write(&z, "<ns:IPC-2581 xmlns:ns=\"x\">").unwrap();
        assert_eq!(kind_of(&z), Some(SourceKind::Ipc2581));
        let b = dir.path().join("other.xml");
        std::fs::write(&b, "<svg/>").unwrap();
        assert_eq!(kind_of(&b), None);
        assert_eq!(kind_of(&dir.path().join("missing.xml")), None);
        assert_eq!(format_name(SourceKind::Ipc2581), "ipc2581");
        let (k, p) = format_of(&ask(&a, Some("ipc2581"))).unwrap();
        assert_eq!((k, p), (SourceKind::Ipc2581, a.clone()));
        let e = format_of(&ask(&a, Some("altium"))).unwrap_err();
        assert!(
            e.message.contains("an IPC-2581 file, not altium"),
            "{}",
            e.message
        );
        let e = format_of(&ask(&b, None)).unwrap_err();
        assert_eq!(e.code, Code::ImportUnsupported);
        assert_eq!(e.details["reason"], "not_ipc2581");
        assert_eq!(
            serde_json::to_value(SourceKind::Ipc2581).unwrap(),
            "ipc2581"
        );
    }

    #[test]
    fn altium_files_are_taken_by_their_extension_case_free() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.PrjPcb"), "").unwrap();
        let (k, p) = format_of(&ask(dir.path(), None)).unwrap();
        assert_eq!(k, SourceKind::Altium);
        assert!(p.ends_with("x.PrjPcb"));
        let sch = dir.path().join("y.SCHDOC");
        std::fs::write(&sch, "").unwrap();
        assert_eq!(
            format_of(&ask(&sch, Some("altium"))).unwrap().0,
            SourceKind::Altium
        );
        let e = format_of(&ask(&sch, Some("kicad"))).unwrap_err();
        assert_eq!(e.code, Code::ImportUnsupported);
        assert!(
            e.message.contains("an Altium file, not kicad"),
            "{}",
            e.message
        );
        std::fs::write(dir.path().join("x.kicad_pro"), "").unwrap();
        let e = format_of(&ask(dir.path(), None)).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    fn project_with_record() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/demo.kicad_pro"), "{}").unwrap();
        let r = Record {
            findings: None,
            footprints: None,
            texts: Default::default(),
            rounded: Vec::new(),
            source: SourceKind::Kicad,
            files: [(
                "../src/demo.kicad_pro".to_owned(),
                blake3::hash(b"{}").to_hex().to_string(),
            )]
            .into(),
            options: Options {
                layout: Layout::Keep,
                design: None,
                board: None,
                pcb: None,
                scope: None,
            },
            ryueda: "0.0.0".into(),
            written: Default::default(),
        };
        std::fs::create_dir_all(root.join("imports")).unwrap();
        std::fs::write(
            root.join("imports/demo.json"),
            crate::doc::to_string(&r, KIND, record::FORMAT),
        )
        .unwrap();
        let s = Session::open(&root).unwrap();
        (dir, s)
    }

    fn reader_at(path: &Path, _: &Job) -> Result<(Import, Vec<PathBuf>)> {
        Ok((
            crate::import::write::tests::two_level_model(),
            vec![path.to_path_buf()],
        ))
    }

    fn empty() -> (tempfile::TempDir, Session, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let src = dir.path().join("src/demo.kicad_pro");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, "{}").unwrap();
        let s = Session::open(&root).unwrap();
        (dir, s, src)
    }

    #[test]
    fn an_import_reads_plans_and_writes_once_and_records_what_it_wrote() {
        let (_dir, mut s, src) = empty();
        let ask = Ask {
            path: src.clone(),
            ..Ask::default()
        };
        let a = design_with(&mut s, &ask, None, &Job::default(), reader_at).unwrap();
        assert_eq!(a["name"], "demo");
        let rec = record::read(
            &std::fs::read(s.root().join("imports/demo.json")).unwrap(),
            "x",
        )
        .unwrap();
        assert_eq!(rec.files.keys().next().unwrap(), "../src/demo.kicad_pro");
        assert!(!rec.written.is_empty());
        for (path, h) in &rec.written {
            assert_eq!(
                &hash(&std::fs::read(s.root().join(path)).unwrap()),
                h,
                "{path}"
            );
        }
        assert!(!rec.written.contains_key("imports/demo.json"));
        // Again under the same name: refused, naming forget.
        let e = design_with(&mut s, &ask, None, &Job::default(), reader_at).unwrap_err();
        assert_eq!(e.code, Code::ImportExists);
    }

    /// The model with a board, its resistor's footprint carrying a 3D
    /// model.
    fn reader_modelled(path: &Path, _: &Job) -> Result<(Import, Vec<PathBuf>)> {
        let mut m = crate::import::write::tests::with_board();
        let step: Arc<[u8]> = (std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/models/body_r0603.step"),
        )
        .unwrap())
        .into();
        for f in m.library.footprints.values_mut() {
            f.footprint.models = crate::footprint::tests::r0402().models;
            f.footprint.models.truncate(1);
            f.models = vec![(step.clone(), "/x/R_0402.step".into())];
        }
        Ok((m, vec![path.to_path_buf()]))
    }

    /// An import stopped before its record (#2954) whose 3D model somebody
    /// edited since: refused, the model alone named, and left as it is.
    /// Untouched, it is picked up.
    #[test]
    fn a_stopped_imports_edited_model_is_named_alone() {
        let (dir, mut s, src) = empty();
        let ask = Ask {
            path: src,
            ..Ask::default()
        };
        design_with(&mut s, &ask, None, &Job::default(), reader_modelled).unwrap();
        let root = s.root().to_path_buf();
        let record = root.join("imports/demo.json");
        let model = root.join("library/models/r_0402.step");
        let whole = std::fs::read(&model).unwrap();
        std::fs::remove_file(&record).unwrap();
        let mut edited = whole.clone();
        edited.push(b'\n');
        std::fs::write(&model, &edited).unwrap();
        let mut s = Session::open(&root).unwrap();
        let e = design_with(&mut s, &ask, None, &Job::default(), reader_modelled).unwrap_err();
        assert_eq!(e.code, Code::ImportIdTaken);
        assert_eq!(e.details["files"], json!(["library/models/r_0402.step"]));
        assert_eq!(e.details["path"], "library/models/r_0402.step");
        assert_eq!(std::fs::read(&model).unwrap(), edited);
        assert!(!record.exists());
        std::fs::write(&model, &whole).unwrap();
        let mut s = Session::open(&root).unwrap();
        let a = design_with(&mut s, &ask, None, &Job::default(), reader_modelled).unwrap();
        assert!(a["resumed"]["already_there"].as_u64().unwrap() > 0, "{a}");
        drop(dir);
    }

    /// The two-level model with R2's value changed: the source moved.
    fn reader_moved(path: &Path, _: &Job) -> Result<(Import, Vec<PathBuf>)> {
        let mut m = crate::import::write::tests::two_level_model();
        let d = m.design.as_mut().unwrap();
        let c = d
            .blocks
            .values_mut()
            .flat_map(|b| b.components.values_mut())
            .find(|c| c.refdes == "R2")
            .unwrap();
        c.value = Some("22k".into());
        Ok((m, vec![path.to_path_buf()]))
    }

    #[test]
    fn an_update_takes_what_the_source_moved_and_nothing_twice() {
        let (_dir, mut s, src) = empty();
        let ask = Ask {
            path: src.clone(),
            ..Ask::default()
        };
        design_with(&mut s, &ask, None, &Job::default(), reader_at).unwrap();
        let up = UpdateAsk {
            name: "demo".into(),
            ..UpdateAsk::default()
        };
        // The source unchanged: nothing written.
        let rev = s.project().revision.clone();
        let a = update_with(&mut s, &up, None, &Job::default(), reader_at).unwrap();
        assert_eq!(s.project().revision, rev, "{a}");
        for k in ["added", "changed", "deleted", "kept", "conflicts"] {
            assert_eq!(a[k], json!([]), "{k}: {a}");
        }
        // R2's value moved: its component file changes, and the record
        // holds the source's new version.
        let a = update_with(&mut s, &up, None, &Job::default(), reader_moved).unwrap();
        let changed: Vec<&str> = a["changed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(changed.iter().any(|p| p.contains("/components/")), "{a}");
        assert_eq!(a["conflicts"], json!([]));
        let rec = record::read(
            &std::fs::read(s.root().join("imports/demo.json")).unwrap(),
            "x",
        )
        .unwrap();
        for p in &changed {
            assert_eq!(
                &hash(&std::fs::read(s.root().join(p)).unwrap()),
                &rec.written[*p],
                "{p}"
            );
        }
        // Again: nothing more.
        let rev = s.project().revision.clone();
        let a = update_with(&mut s, &up, None, &Job::default(), reader_moved).unwrap();
        assert_eq!(s.project().revision, rev, "{a}");
        // Our edit to that file, then the source back to 10k: a conflict,
        // ours kept; taken with Take::All.
        let path = changed[0].to_owned();
        let ours = std::fs::read_to_string(s.root().join(&path))
            .unwrap()
            .replace("22k", "47k");
        let mut w = Writes::default();
        w.0.push((path.clone(), Some(ours)));
        commit(&mut s, "ours", w).unwrap();
        let a = update_with(&mut s, &up, None, &Job::default(), reader_at).unwrap();
        assert_eq!(a["conflicts"].as_array().unwrap().len(), 1, "{a}");
        assert!(
            std::fs::read_to_string(s.root().join(&path))
                .unwrap()
                .contains("47k")
        );
        let take = UpdateAsk {
            take: crate::import::update::Take::All,
            ..up.clone()
        };
        let a = update_with(&mut s, &take, None, &Job::default(), reader_moved).unwrap();
        assert_eq!(a["conflicts"][0]["details"]["taken"], true, "{a}");
        assert!(
            std::fs::read_to_string(s.root().join(&path))
                .unwrap()
                .contains("22k")
        );
    }

    fn reader_board(path: &Path, _: &Job) -> Result<(Import, Vec<PathBuf>)> {
        Ok((
            crate::import::write::tests::with_board(),
            vec![path.to_path_buf()],
        ))
    }

    /// [`reader_board`] with R2's value changed.
    fn reader_board_moved(path: &Path, _: &Job) -> Result<(Import, Vec<PathBuf>)> {
        let mut m = crate::import::write::tests::with_board();
        let d = m.design.as_mut().unwrap();
        let c = d
            .blocks
            .values_mut()
            .flat_map(|b| b.components.values_mut())
            .find(|c| c.refdes == "R2")
            .unwrap();
        c.value = Some("22k".into());
        Ok((m, vec![path.to_path_buf()]))
    }

    /// [`reader_board`] with R1's track to its via drawn as Zuken draws one
    /// (#2118): wide, a neck, wide again, and with [`AREAS`] the tapers
    /// between them and a fillet on R1's pad 1, as copper drawings.
    fn reader_tapers(path: &Path, _: &Job) -> Result<(Import, Vec<PathBuf>)> {
        use crate::board::file::{CopperLayer, Track};
        use crate::footprint::{Graphic, Shape};
        use crate::import::model::{Key, NetRef};
        let mut m = crate::import::write::tests::with_board();
        let b = m.boards.values_mut().next().unwrap();
        let r1 = b.placements.keys().next().unwrap().clone();
        b.tracks.clear();
        for (id, w, x0, x1) in [
            ("wide1", 250_000, 5_510_000, 7_000_000),
            ("neck", 150_000, 7_400_000, 8_600_000),
            ("wide2", 250_000, 9_000_000, 10_000_000),
        ] {
            b.tracks.insert(
                Key::new("track", id),
                (
                    NetRef::Pad(r1.clone(), "2".into()),
                    Track::straight(
                        String::new(),
                        CopperLayer::Top,
                        w,
                        vec![[x0, 5_000_000], [x1, 5_000_000]],
                    ),
                ),
            );
        }
        if GND_TOP.with(|g| g.get()) {
            for (_, p) in b.pours.values_mut() {
                p.layer = CopperLayer::Top;
                p.islands = crate::board::pour::Islands::Keep;
            }
        }
        if AREAS.with(|a| a.get()) {
            for (id, x0, x1) in TAPERS {
                b.drawings.insert(
                    Key::new("drawing", id),
                    Graphic {
                        layer: "copper.top".into(),
                        shape: Shape::Polygon {
                            points: vec![
                                [x0, 4_940_000],
                                [x1, 4_940_000],
                                [x1, 5_060_000],
                                [x0, 5_060_000],
                            ],
                            width_nm: 0,
                            fill: true,
                        },
                    },
                );
            }
        }
        if AREAS.with(|a| a.get()) && LABEL.with(|l| l.get()) {
            b.drawings.insert(
                Key::new("drawing", "label"),
                Graphic {
                    layer: "copper.top".into(),
                    shape: Shape::Text {
                        text: "REV".into(),
                        at: [7_225_000, 2_500_000],
                        rotation_mdeg: 0,
                        size_nm: [1_000_000, 1_000_000],
                        thickness_nm: 150_000,
                        hidden: false,
                        mirrored: None,
                        justify: None,
                        outline: None,
                    },
                },
            );
        }
        Ok((m, vec![path.to_path_buf()]))
    }

    const TAPERS: [(&str, i64, i64); 3] = [
        ("taper1", 7_000_000, 7_400_000),
        ("taper2", 8_600_000, 9_000_000),
        ("fillet", 3_000_000, 4_490_000),
    ];

    thread_local! {
        /// Whether [`reader_tapers`] reads the small areas: main before
        /// ryueda 27.C left them out.
        static AREAS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// Whether its GND pour is on the top, where the tapers lie.
        static GND_TOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// Whether it draws a copper text of no net with its areas, as an
        /// Altium board does (#2175).
        static LABEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// A drawing of [`TAPERS`]'s path in the board's folder.
    fn taper(b: &crate::id::Id, id: &str) -> String {
        let name = crate::id::Id::parse("demo", "import").unwrap();
        let d = crate::import::write::id_of(&name, &crate::import::model::Key::new("drawing", id));
        crate::board::file::route_path(b, crate::board::file::DRAWINGS, &d)
    }

    /// [`reader_tapers`] imported without its areas, `edit` committed as
    /// the user's, and an update that reads them: the tapers that came
    /// in, by name, the answer, and the session. Every file the user
    /// wrote keeps its bytes, and a second update writes and says
    /// nothing.
    fn tapers_after(
        edit: impl Fn(&Session, &crate::id::Id) -> Writes,
    ) -> (Vec<&'static str>, Value, tempfile::TempDir, Session) {
        AREAS.with(|a| a.set(false));
        let (dir, mut s, b) = imported_with(reader_tapers);
        let w = edit(&s, &b);
        let mine: Vec<(String, String)> =
            w.0.iter()
                .filter_map(|(p, t)| Some((p.clone(), t.clone()?)))
                .collect();
        if !mine.is_empty() {
            commit(&mut s, "ours", w).unwrap();
        }
        AREAS.with(|a| a.set(true));
        let up = UpdateAsk {
            name: "demo".into(),
            ..UpdateAsk::default()
        };
        let a = update_with(&mut s, &up, None, &Job::default(), reader_tapers).unwrap();
        for (p, t) in &mine {
            assert_eq!(&std::fs::read_to_string(s.root().join(p)).unwrap(), t);
        }
        let came: Vec<&str> = TAPERS
            .iter()
            .map(|t| t.0)
            .filter(|t| s.root().join(taper(&b, t)).exists())
            .collect();
        let before = s.project().revision.clone();
        let again = update_with(&mut s, &up, None, &Job::default(), reader_tapers).unwrap();
        assert_eq!(again["conflicts"], json!([]), "{again}");
        assert_eq!(again["added"], json!([]));
        assert_eq!(s.project().revision, before);
        (came, a, dir, s)
    }

    /// A user's file of the board: track `key`'s, changed.
    fn track_changed(
        s: &Session,
        b: &crate::id::Id,
        key: &str,
        f: impl Fn(&mut crate::board::file::Track),
    ) -> Writes {
        let name = crate::id::Id::parse("demo", "import").unwrap();
        let id = crate::import::write::id_of(&name, &crate::import::model::Key::new("track", key));
        let mut t = s.project().boards[b].tracks[&id].item.clone().unwrap();
        f(&mut t);
        let mut w = Writes::default();
        w.0.push((
            crate::board::file::route_path(b, crate::board::file::TRACKS, &id),
            Some(crate::canonical::to_string(&crate::board::file::value(
                &t,
                crate::board::file::TRACK_KIND,
            ))),
        ));
        w
    }

    fn shorts(s: &mut Session) -> usize {
        let b = s.project().boards.keys().next().unwrap().clone();
        let c = crate::board::drc::check(s.project(), &s.project().boards[&b]).unwrap();
        c.findings
            .iter()
            .filter(|f| f.code == Code::NetShort)
            .count()
    }

    /// #2118: small areas an older import left out come in on an update,
    /// and join the net they were drawn to join.
    #[test]
    fn an_update_brings_in_the_areas_an_older_import_left_out() {
        // Whether R1's track and its via's are one piece of copper.
        let joined = |s: &Session| {
            use crate::board::layout::Key as At;
            let b = s.project().boards.values().next().unwrap();
            let c = crate::board::drc::check(s.project(), b).unwrap().conn;
            let name = crate::id::Id::parse("demo", "import").unwrap();
            let on = |key: &str| {
                let k = crate::import::model::Key::new("track", key);
                let id = crate::import::write::id_of(&name, &k);
                let at = ryu_copper::connect::Node::Piece(At::Track(id.to_string()), 0);
                c.copper.island_of(&at).unwrap()
            };
            on("wide1") == on("wide2")
        };
        AREAS.with(|a| a.set(false));
        let (_d, s, _) = imported_with(reader_tapers);
        assert!(!joined(&s), "two gaps, as main imports it");
        let (came, a, _dir, s) = tapers_after(|_, _| Writes::default());
        assert_eq!(came, ["taper1", "taper2", "fillet"], "{a}");
        assert_eq!(a["conflicts"], json!([]));
        assert!(joined(&s));
    }

    /// The neck between them rerouted: both its tapers stay out.
    #[test]
    fn an_update_leaves_out_the_areas_beside_copper_edited_here() {
        let (came, a, _dir, mut s) = tapers_after(|s, b| {
            track_changed(s, b, "neck", |t| {
                for p in &mut t.points {
                    p[1] += 2_000_000;
                }
            })
        });
        assert_eq!(came, ["fillet"], "{a}");
        let c = &a["conflicts"][0]["details"];
        assert_eq!(a["conflicts"].as_array().unwrap().len(), 1, "{a}");
        assert_eq!(
            (&c["reason"], &c["count"], &c["layer"]),
            (&json!("copper_edited"), &json!(2), &json!("copper.top"))
        );
        // One asked for by its path comes in.
        let one = c["paths"][0].as_str().unwrap().to_owned();
        let up = UpdateAsk {
            name: "demo".into(),
            take: crate::import::update::Take::Paths([one.clone()].into()),
            ..UpdateAsk::default()
        };
        let a = update_with(&mut s, &up, None, &Job::default(), reader_tapers).unwrap();
        assert_eq!(a["added"], json!([one]), "{a}");
    }

    /// The user's own track of another net through a taper's place: that
    /// taper stays out, and nothing is shorted.
    #[test]
    fn an_update_leaves_out_an_area_that_would_short_here() {
        let (came, a, _dir, mut s) = tapers_after(|s, b| {
            let gnd = s.project().boards[b].pours.values().next().unwrap();
            let t = crate::board::file::Track::straight(
                gnd.item.as_ref().unwrap().net.clone(),
                crate::board::file::CopperLayer::Top,
                100_000,
                vec![[7_225_000, 3_000_000], [7_225_000, 7_000_000]],
            );
            let mut w = Writes::default();
            w.put(
                crate::board::file::route_path(
                    b,
                    crate::board::file::TRACKS,
                    &crate::id::Id::parse("mine", "track").unwrap(),
                ),
                &t,
                crate::board::file::TRACK_KIND,
            );
            w
        });
        assert_eq!(came, ["taper2", "fillet"], "{a}");
        let c = &a["conflicts"][0]["details"];
        assert_eq!(
            (&c["reason"], &c["count"]),
            (&json!("would_short"), &json!(1))
        );
        assert_eq!(shorts(&mut s), 0);
    }

    /// A pour of another net: the source's own, which fills where the
    /// taper will lie until it does, keeps it in; one the user drew there
    /// keeps it out.
    #[test]
    fn an_update_asks_a_pour_of_another_net_whose_it_is() {
        let on_top = |s: &Session, b: &crate::id::Id| {
            let l = s.project().boards[b].pours.values().next().unwrap();
            let mut p = l.item.clone().unwrap();
            p.layer = crate::board::file::CopperLayer::Top;
            p.islands = crate::board::pour::Islands::Keep;
            p
        };
        GND_TOP.with(|g| g.set(true));
        let (came, a, _dir, _s) = tapers_after(|_, _| Writes::default());
        GND_TOP.with(|g| g.set(false));
        assert_eq!(came, ["taper1", "taper2", "fillet"], "{a}");
        let (came, a, _dir, _s) = tapers_after(|s, b| {
            let mut w = Writes::default();
            w.put(
                crate::board::file::route_path(
                    b,
                    crate::board::file::POURS,
                    &crate::id::Id::parse("mine", "pour").unwrap(),
                ),
                &on_top(s, b),
                crate::board::file::POUR_KIND,
            );
            w
        });
        // The tapers lie within the pour's clearance of their tracks.
        assert_eq!(came, ["taper1", "taper2"], "{a}");
        assert_eq!(a["conflicts"][0]["details"]["reason"], "would_short");
    }

    /// #2175: copper of no net, an Altium board's text, comes in over a
    /// pour, the source's or the user's, which keeps clear of it; over the
    /// user's own track it would short, and stays out.
    #[test]
    fn an_update_brings_in_a_copper_text_unless_it_lies_on_copper_here() {
        use crate::board::file as bf;
        let mine = crate::id::Id::parse("mine", "copper").unwrap();
        let text_after = |edit: &dyn Fn(&Session, &crate::id::Id) -> Writes| {
            LABEL.with(|l| l.set(true));
            let (_, a, _dir, mut s) = tapers_after(edit);
            LABEL.with(|l| l.set(false));
            let b = s.project().boards.keys().next().unwrap().clone();
            let came = s.root().join(taper(&b, "label")).exists();
            (came, a, shorts(&mut s))
        };
        GND_TOP.with(|g| g.set(true));
        let (came, a, n) = text_after(&|_, _| Writes::default());
        GND_TOP.with(|g| g.set(false));
        assert!(came && n == 0, "{a}");
        let (came, a, n) = text_after(&|s, b| {
            let l = s.project().boards[b].pours.values().next().unwrap();
            let mut p = l.item.clone().unwrap();
            p.layer = bf::CopperLayer::Top;
            let mut w = Writes::default();
            w.put(bf::route_path(b, bf::POURS, &mine), &p, bf::POUR_KIND);
            w
        });
        assert!(came && n == 0, "{a}");
        let (came, a, n) = text_after(&|s, b| {
            let gnd = s.project().boards[b].pours.values().next().unwrap();
            let t = bf::Track::straight(
                gnd.item.as_ref().unwrap().net.clone(),
                bf::CopperLayer::Top,
                100_000,
                vec![[5_000_000, 2_500_000], [9_000_000, 2_500_000]],
            );
            let mut w = Writes::default();
            w.put(bf::route_path(b, bf::TRACKS, &mine), &t, bf::TRACK_KIND);
            w
        });
        assert!(!came && n == 0, "{a}");
        let c = &a["conflicts"][0]["details"];
        assert_eq!(
            (&c["reason"], &c["count"]),
            (&json!("would_short"), &json!(1))
        );
    }

    thread_local! {
        /// The copper texts [`reader_texts`] draws, by place, each in a font
        /// its source only names.
        static TEXTS: std::cell::RefCell<Vec<(&'static str, [i64; 2])>> =
            const { std::cell::RefCell::new(Vec::new()) };
        /// Whether its top holds a strip of R1's and R2's net, and whether a
        /// via joins it to R2's pad.
        static STRIP: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    /// [`reader_board`] with [`TEXTS`] on its top copper, 1 mm high.
    fn reader_texts(path: &Path, _: &Job) -> Result<(Import, Vec<PathBuf>)> {
        use crate::board::file::{Contour, CopperLayer, Op, Via};
        use crate::import::model::{Key, NetRef};
        let mut m = crate::import::write::tests::with_board();
        let b = m.boards.values_mut().next().unwrap();
        if let Some(joined) = STRIP.with(|s| s.get()) {
            // R1's and R2's net joined by the strip alone.
            let net = NetRef::Pad(b.placements.keys().next().unwrap().clone(), "2".into());
            b.pours.clear();
            b.tracks.clear();
            b.vias.clear();
            let mut p = crate::board::pour::Pour::whole("", CopperLayer::Top);
            let to = |x: i64, y: i64| Op::Line { to: [x, y] };
            p.whole = false;
            p.contour = Some(Contour {
                start: [5_300_000, 4_400_000],
                edges: vec![
                    to(16_000_000, 4_400_000),
                    to(16_000_000, 5_600_000),
                    to(5_300_000, 5_600_000),
                    to(5_300_000, 4_400_000),
                ],
            });
            b.pours.insert(Key::new("pour", "strip"), (net.clone(), p));
            if joined {
                b.vias.insert(
                    Key::new("via", "j"),
                    (
                        net,
                        Via {
                            backdrill: None,
                            layers: Default::default(),
                            unused: Default::default(),
                            net: String::new(),
                            at: [15_000_000, 5_510_000],
                            drill_nm: 300_000,
                            diameter_nm: 600_000,
                            from: None,
                            to: None,
                            locked: false,
                        },
                    ),
                );
            }
        }
        for (text, at) in TEXTS.with(|t| t.borrow().clone()) {
            let k = Key::new("drawing", text);
            b.approximate.insert(k.clone(), "truetype");
            b.drawings.insert(
                k,
                crate::footprint::Graphic {
                    layer: "copper.top".into(),
                    shape: crate::footprint::Shape::Text {
                        text: text.into(),
                        at,
                        rotation_mdeg: 0,
                        size_nm: [1_000_000, 1_000_000],
                        thickness_nm: 150_000,
                        hidden: false,
                        mirrored: None,
                        justify: None,
                        outline: None,
                    },
                },
            );
        }
        Ok((m, vec![path.to_path_buf()]))
    }

    /// The copper texts `a` says were left out, and kept.
    fn texts_of(a: &Value) -> (Vec<&str>, Vec<&str>) {
        let of = |code: &str| -> Vec<&str> {
            let mut t: Vec<&str> = a["notes"]["list"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["code"] == code && n["details"]["item"] == "copper texts")
                .flat_map(|n| n["details"]["texts"].as_array().unwrap())
                .map(|t| t["text"].as_str().unwrap())
                .collect();
            t.sort_unstable();
            t
        };
        (of("import_feature_dropped"), of("import_ignored"))
    }

    /// A copper text in a font the source only names comes in where
    /// ryueda's outline of it lies clear, and is left out where it touches
    /// copper or breaks a clearance: an error the source doesn't have. An
    /// update decides the same, and says only what is new.
    #[test]
    fn a_copper_text_of_another_font_comes_in_only_where_it_lies_clear() {
        let texts = |t: &[(&'static str, [i64; 2])]| TEXTS.with(|x| *x.borrow_mut() = t.to_vec());
        let mut all = vec![
            ("CLEAR", [20_000_000, 12_000_000]),
            // On R1's track, and 50 um above it.
            ("TOUCH", [8_000_000, 5_000_000]),
            ("NEAR", [8_000_000, 5_750_000]),
            // Its end 100 um inside the board, or over it.
            ("EDGE", [15_000_000, 19_325_000]),
        ];
        texts(&all);
        let (_dir, mut s, src) = empty();
        let ask = Ask {
            path: src,
            ..Ask::default()
        };
        let a = design_with(&mut s, &ask, None, &Job::default(), reader_texts).unwrap();
        assert_eq!(
            texts_of(&a),
            (vec!["EDGE", "NEAR", "TOUCH"], vec!["CLEAR"]),
            "{a}"
        );
        let said = a["notes"].to_string();
        assert!(said.contains("missing from this board's fabrication files"));
        assert!(said.contains(r#"NEAR\" on copper.top"#), "{said}");
        assert!(said.contains("drawn in ryueda's own font"));
        let b = s.project().boards.keys().next().unwrap().clone();
        assert_eq!(s.project().boards[&b].drawings.len(), 1);
        assert!(
            !s.board_check(&b)
                .unwrap()
                .findings
                .iter()
                .any(|f| f.refs.iter().any(|r| r.contains("drawing/")))
        );
        let up = UpdateAsk {
            name: "demo".into(),
            ..UpdateAsk::default()
        };
        let rev = s.project().revision.clone();
        let a = update_with(&mut s, &up, None, &Job::default(), reader_texts).unwrap();
        assert_eq!(s.project().revision, rev, "{a}");
        assert_eq!(texts_of(&a), (vec![], vec![]), "{a}");
        assert_eq!(a["kept"], json!([]), "{a}");
        assert_eq!(a["conflicts"], json!([]), "{a}");
        // Only the new one is said, and one that has come clear.
        all.push(("ALSO", [8_000_000, 4_250_000]));
        all[2].1 = [20_000_000, 9_000_000];
        texts(&all);
        let a = update_with(&mut s, &up, None, &Job::default(), reader_texts).unwrap();
        assert_eq!(texts_of(&a), (vec!["ALSO"], vec!["NEAR"]), "{a}");
        assert_eq!(s.project().boards[&b].drawings.len(), 2);
    }

    /// One whose clearance would cut a pour that holds a net together is
    /// left out; where the pour joins nothing past it, it comes in.
    #[test]
    fn a_copper_text_of_another_font_never_cuts_a_net() {
        TEXTS.with(|x| *x.borrow_mut() = vec![("HHHH", [10_000_000, 5_000_000])]);
        for joined in [false, true] {
            STRIP.with(|s| s.set(Some(joined)));
            let (_dir, mut s, src) = empty();
            let ask = Ask {
                path: src,
                ..Ask::default()
            };
            let a = design_with(&mut s, &ask, None, &Job::default(), reader_texts).unwrap();
            assert_eq!(texts_of(&a).0.len(), usize::from(joined), "{joined}: {a}");
            assert_eq!(texts_of(&a).1.len(), usize::from(!joined), "{joined}: {a}");
        }
    }

    /// A part moved: the areas on its pads stay out.
    #[test]
    fn an_update_leaves_out_the_areas_of_a_part_moved_here() {
        let (came, a, _dir, _s) = tapers_after(|s, b| {
            let (r, pl) = s.project().boards[b]
                .placements
                .iter()
                .find(|(_, p)| p.item.as_ref().unwrap().rotation_mdeg == 0)
                .unwrap();
            let mut pl = pl.item.clone().unwrap();
            pl.at[1] += 3_000_000;
            let mut w = Writes::default();
            w.put(
                crate::board::file::placement_path(b, r),
                &pl,
                crate::board::file::PLACEMENT_KIND,
            );
            w
        });
        assert_eq!(came, ["taper1", "taper2"], "{a}");
        assert_eq!(a["conflicts"][0]["details"]["reason"], "copper_edited");
    }

    /// An import with a board, its board checked once as a session keeps
    /// it, and the board's ID.
    fn imported_board() -> (tempfile::TempDir, Session, crate::id::Id) {
        imported_with(reader_board)
    }

    /// [`imported_board`] through `read`.
    fn imported_with(read: Reader) -> (tempfile::TempDir, Session, crate::id::Id) {
        let (dir, mut s, src) = empty();
        let ask = Ask {
            path: src,
            ..Ask::default()
        };
        design_with(&mut s, &ask, None, &Job::default(), read).unwrap();
        let b = s.project().boards.keys().next().unwrap().clone();
        s.board_check(&b).unwrap();
        (dir, s, b)
    }

    /// ryueda 23.E (#1769): an update judges the planned board by carrying
    /// the session's kept check, never by a check from nothing.
    #[test]
    fn an_import_update_builds_no_fresh_check() {
        let (_dir, mut s, b) = imported_board();
        let up = UpdateAsk {
            name: "demo".into(),
            ..UpdateAsk::default()
        };
        let fresh = crate::board::drc::FRESH.with(|c| c.get());
        let a = update_with(&mut s, &up, None, &Job::default(), reader_board_moved).unwrap();
        assert!(!a["changed"].as_array().unwrap().is_empty(), "{a}");
        s.board_check(&b).unwrap();
        assert_eq!(
            crate::board::drc::FRESH.with(|c| c.get()) - fresh,
            0,
            "no board check built from nothing"
        );
    }

    thread_local! {
        /// Which edit [`reader_edited`] makes to the board's source.
        static EDIT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Whether [`reader_edited`]'s source never judged vias in pads,
        /// so an update forks the kept check for its via-in-pad step.
        static UNCHECKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// [`reader_board`] with one edit, by [`EDIT`]: none, R2's value, R2
    /// moved, track t1 gone, the pour's rail renamed, the Power class's
    /// track width.
    fn reader_edited(path: &Path, _: &Job) -> Result<(Import, Vec<PathBuf>)> {
        let (mut m, files) = match EDIT.with(|e| e.get()) {
            1 => reader_board_moved(path, &Job::default())?,
            _ => (
                crate::import::write::tests::with_board(),
                vec![path.to_path_buf()],
            ),
        };
        let b = m.boards.values_mut().next().unwrap();
        if UNCHECKED.with(|u| u.get()) {
            b.via_in_pad_from = Some(crate::import::model::ViaInPadFrom::Unchecked {
                source: "demo.kicad_pcb".into(),
                why: "KiCad's DRC doesn't judge vias in pads".into(),
            });
        }
        match EDIT.with(|e| e.get()) {
            2 => {
                for p in b.placements.values_mut() {
                    if p.rotation_mdeg == 90_000 {
                        p.at[0] += 3_000_000;
                    }
                }
            }
            3 => {
                b.tracks
                    .retain(|_, (_, t)| t.width_nm != 250_000 || t.points[0] == [0, 0]);
            }
            4 => {
                for (r, _) in b.pours.values_mut() {
                    *r = crate::import::model::NetRef::Rail("VIN".into());
                }
            }
            5 => {
                for r in b.class_rules.values_mut() {
                    r.track_width_nm = Some(600_000);
                }
            }
            6 | 7 => {
                // A via in R1's pad 2, which the source never judged; 7
                // changes R2's value too.
                use crate::board::file::Via;
                b.via_in_pad_from = Some(crate::import::model::ViaInPadFrom::Unchecked {
                    source: "demo.kicad_pcb".into(),
                    why: "KiCad's DRC doesn't judge vias in pads".into(),
                });
                let r1 = match &b.vias.values().next().unwrap().0 {
                    crate::import::model::NetRef::Pad(r, _) => r.clone(),
                    crate::import::model::NetRef::Rail(_) => unreachable!(),
                };
                b.vias.insert(
                    crate::import::model::Key {
                        kind: "via",
                        key: "v2".into(),
                    },
                    (
                        crate::import::model::NetRef::Pad(r1, "2".into()),
                        Via {
                            layers: Default::default(),
                            unused: Default::default(),
                            net: String::new(),
                            at: [5_510_000, 5_000_000],
                            drill_nm: 200_000,
                            diameter_nm: 400_000,
                            from: None,
                            to: None,
                            locked: false,
                            backdrill: None,
                        },
                    ),
                );
                if EDIT.with(|e| e.get()) == 7 {
                    let d = m.design.as_mut().unwrap();
                    let c = d
                        .blocks
                        .values_mut()
                        .flat_map(|b| b.components.values_mut())
                        .find(|c| c.refdes == "R2")
                        .unwrap();
                    c.value = Some("22k".into());
                }
            }
            _ => {}
        }
        Ok((m, files))
    }

    /// ryueda 23.E: the findings an update records, judged by carrying the
    /// kept check, are those a whole check of the board as it was written
    /// finds, for each kind of edit the source makes.
    #[test]
    fn the_carried_check_equals_a_fresh_one() {
        // Unchecked: the via-in-pad step's fork, judged under the planned
        // rules file, is what the record keeps.
        for (edit, unchecked) in (1..=5).flat_map(|e| [(e, false), (e, true)]) {
            let (_dir, mut s, b) = imported_board();
            UNCHECKED.with(|u| u.set(unchecked));
            EDIT.with(|e| e.set(edit));
            let up = UpdateAsk {
                name: "demo".into(),
                ..UpdateAsk::default()
            };
            let a = update_with(&mut s, &up, None, &Job::default(), reader_edited).unwrap();
            EDIT.with(|e| e.set(0));
            UNCHECKED.with(|u| u.set(false));
            assert_eq!(a["conflicts"], json!([]), "edit {edit}: {a}");
            let rec = record::read(
                &std::fs::read(s.root().join("imports/demo.json")).unwrap(),
                "x",
            )
            .unwrap();
            let p = s.project();
            let whole = crate::board::drc::check(p, &p.boards[&b]).unwrap();
            let mut want = super::super::carried::carried_of(&whole.findings);
            want.sort_by(|a, b| a.id.cmp(&b.id));
            want.dedup_by(|a, b| a.id == b.id);
            assert_eq!(
                rec.findings.unwrap(),
                want,
                "edit {edit}, unchecked {unchecked}"
            );
        }
    }

    /// ryueda 23.E: an update's via-in-pad step reads the planned board's
    /// shapes from the kept check, carried, and writes the waivers the
    /// import wrote.
    #[test]
    fn via_in_pad_waives_the_same_vias_through_a_fork() {
        EDIT.with(|e| e.set(6));
        let (_dir, mut s, b) = imported_with(reader_edited);
        let rules =
            crate::source::join(&crate::board::file::board_dir(&b), crate::board::RULES_FILE);
        let waivers = std::fs::read_to_string(s.root().join(&rules)).unwrap();
        assert!(waivers.contains("vias in pads"), "{waivers}");
        let fresh = crate::board::drc::FRESH.with(|c| c.get());
        EDIT.with(|e| e.set(7));
        let up = UpdateAsk {
            name: "demo".into(),
            ..UpdateAsk::default()
        };
        let a = update_with(&mut s, &up, None, &Job::default(), reader_edited).unwrap();
        EDIT.with(|e| e.set(0));
        assert!(!a["changed"].as_array().unwrap().is_empty(), "{a}");
        assert_eq!(
            std::fs::read_to_string(s.root().join(&rules)).unwrap(),
            waivers
        );
        assert_eq!(
            crate::board::drc::FRESH.with(|c| c.get()) - fresh,
            0,
            "no board check built from nothing"
        );
        let rec = record::read(
            &std::fs::read(s.root().join("imports/demo.json")).unwrap(),
            "x",
        )
        .unwrap();
        let p = s.project();
        let whole = crate::board::drc::check(p, &p.boards[&b]).unwrap();
        let mut want = super::super::carried::carried_of(&whole.findings);
        want.sort_by(|a, b| a.id.cmp(&b.id));
        want.dedup_by(|a, b| a.id == b.id);
        assert_eq!(rec.findings.unwrap(), want);
    }

    /// ryueda 23.E (#1686): an update whose source planned what the record
    /// says it wrote keeps the record's findings and judges no board; one
    /// with a value changed judges them again.
    #[test]
    fn an_update_with_nothing_changed_keeps_the_records_findings() {
        let (_dir, mut s, _b) = imported_board();
        let rec_path = s.root().join("imports/demo.json");
        let before = std::fs::read(&rec_path).unwrap();
        let up = UpdateAsk {
            name: "demo".into(),
            ..UpdateAsk::default()
        };
        let judged = super::super::carried::JUDGED.with(|c| c.get());
        let a = update_with(&mut s, &up, None, &Job::default(), reader_board).unwrap();
        assert_eq!(a["changed"], json!([]), "{a}");
        assert_eq!(std::fs::read(&rec_path).unwrap(), before);
        assert_eq!(
            super::super::carried::JUDGED.with(|c| c.get()),
            judged,
            "nothing the board reads moved: no board judged"
        );
        update_with(&mut s, &up, None, &Job::default(), reader_board_moved).unwrap();
        assert_eq!(
            super::super::carried::JUDGED.with(|c| c.get()),
            judged + 1,
            "a value changed: the planned boards judged"
        );
    }

    /// The import's record.
    fn record_of(s: &Session) -> Record {
        record::read(
            &std::fs::read(s.root().join("imports/demo.json")).unwrap(),
            "x",
        )
        .unwrap()
    }

    /// Commits one file of the user's own.
    fn users(s: &mut Session, path: String, text: String) {
        let mut w = Writes::default();
        w.0.push((path, Some(text)));
        commit(s, "the user's own", w).unwrap();
    }

    /// Each kind of file a user can add to an imported board, every one
    /// making findings: with the source's copper (a track joining R1's pads,
    /// a via in one, a pour of another net all within one's clearance, a
    /// text over one), or alone (a part with no placement).
    fn users_files(s: &Session, b: &crate::id::Id) -> Vec<(&'static str, String, String)> {
        let board = &s.project().boards[b];
        let gnd = &board.pours.values().next().unwrap().item;
        let gnd = gnd.as_ref().unwrap().net.clone();
        let mid = &board.tracks.values().next().unwrap().item;
        let mid = mid.as_ref().unwrap().net.clone();
        let mm = 1_000_000;
        let at = |folder: &str| format!("boards/{b}/{folder}/mine1.json");
        let track = json!({
            "format": 1, "kind": "ryueda.track", "layer": "top", "net": mid,
            "points": [[5 * mm - 510_000, 5 * mm], [5 * mm + 510_000, 5 * mm]], "width_nm": 250_000,
        });
        let via = json!({
            "format": 1, "kind": "ryueda.via", "net": gnd,
            "at": [5 * mm + 510_000, 5 * mm], "drill_nm": 300_000, "diameter_nm": 600_000,
        });
        let files = s.files();
        let of = |folder: &str| {
            let (p, text) = files.iter().find(|(p, _)| p.contains(folder)).unwrap();
            (
                p.rsplit_once('/').unwrap().0.to_owned(),
                serde_json::from_slice::<Value>(text).unwrap(),
            )
        };
        let (_, mut pour) = of("/pours/");
        pour["net"] = json!(mid);
        pour["layer"] = json!("top");
        pour.as_object_mut().unwrap().remove("whole");
        let (x, y) = (5 * mm - 510_000, 5 * mm);
        let to = |x: i64, y: i64| json!({"type": "line", "to": [x, y]});
        pour["contour"] = json!({"start": [x, y], "edges": [
            to(x + 50_000, y), to(x + 50_000, y + 50_000), to(x, y + 50_000), to(x, y),
        ]});
        let drawing = json!({
            "format": 1, "kind": "ryueda.board-drawing", "layer": "silk.top", "type": "text",
            "at": [5 * mm + 510_000, 5 * mm], "text": "MINE", "size_nm": [mm, mm],
            "thickness_nm": 150_000, "rotation_mdeg": 0,
        });
        let (folder, mut c) = of("/components/");
        c["refdes"] = json!("R9");
        let part = format!("{folder}/mine1.json");
        vec![
            ("track", at("tracks"), track.to_string()),
            ("via", at("vias"), via.to_string()),
            ("pour", at("pours"), pour.to_string()),
            ("drawing", at("drawings"), drawing.to_string()),
            ("part", part, c.to_string()),
        ]
    }

    /// #2334: what the user added to an imported board is never the
    /// source's. An update that takes a source change records the findings,
    /// and waives the vias in pads, it would with none of the user's files
    /// there.
    #[test]
    fn an_update_never_records_the_users_findings() {
        let up = UpdateAsk {
            name: "demo".into(),
            ..UpdateAsk::default()
        };
        for unchecked in [false, true] {
            UNCHECKED.with(|u| u.set(unchecked));
            let update = |s: &mut Session, b: &crate::id::Id| {
                EDIT.with(|e| e.set(1));
                update_with(s, &up, None, &Job::default(), reader_edited).unwrap();
                EDIT.with(|e| e.set(0));
                let rules = format!("boards/{b}/{}", crate::board::RULES_FILE);
                (
                    record_of(s).findings.unwrap(),
                    std::fs::read_to_string(s.root().join(rules)).ok(),
                )
            };
            let (_dir, mut s, b) = imported_with(reader_edited);
            let want = update(&mut s, &b);
            let theirs = users_files(&s, &b);
            let ids = |s: &mut Session| -> std::collections::BTreeSet<String> {
                let c = s.board_check(&b).unwrap();
                c.findings.iter().map(|f| f.id.clone()).collect()
            };
            let clean = ids(&mut s);
            for (kind, path, text) in theirs {
                let (_dir, mut s, b) = imported_with(reader_edited);
                users(&mut s, path.clone(), text);
                assert!(
                    ids(&mut s).difference(&clean).next().is_some(),
                    "{kind}: makes a finding"
                );
                let got = update(&mut s, &b);
                assert_eq!(got, want, "{kind}, unchecked {unchecked}");
                assert!(s.root().join(&path).is_file(), "{kind}: still there");
            }
        }
        UNCHECKED.with(|u| u.set(false));
    }

    /// #2334: `import check` holds the project to the source alone, so a
    /// short the user drew is one the source doesn't have.
    #[test]
    fn a_check_names_the_short_the_user_drew() {
        let (_dir, mut s, b) = imported_board();
        check_with(&s, "demo", &Job::default(), reader_board).unwrap();
        let (_, path, text) = users_files(&s, &b).remove(0);
        users(&mut s, path, text);
        let e = check_with(&s, "demo", &Job::default(), reader_board).unwrap_err();
        assert_eq!(e.code, Code::CheckFailed);
        let shorts = &e.details["report"]["copper"]["shorts"];
        assert_eq!(shorts.as_array().unwrap().len(), 1, "{shorts}");
    }

    /// #2334: a record another ryueda judged may hold the user's findings:
    /// the first update judges the source's boards again, though the source
    /// moved nothing, and the next keeps them.
    #[test]
    fn a_record_judged_by_another_ryueda_is_judged_again_once() {
        let (_dir, mut s, b) = imported_board();
        let clean = record_of(&s);
        let (_, path, text) = users_files(&s, &b).remove(3);
        users(&mut s, path, text);
        let c = s.board_check(&b).unwrap();
        let mut old = clean.clone();
        old.ryueda = "0.4.0".into();
        old.findings = Some(super::super::carried::carried_of(&c.findings));
        assert_ne!(old.findings, clean.findings);
        users(
            &mut s,
            "imports/demo.json".into(),
            crate::doc::to_string(&old, KIND, record::FORMAT),
        );
        let up = UpdateAsk {
            name: "demo".into(),
            ..UpdateAsk::default()
        };
        // Their text over the pad waived as the source's, by the old record.
        crate::board::rulecmd::waive_import(&mut s, b.as_str(), "demo", &[], "me", None).unwrap();
        let a = update_with(&mut s, &up, None, &Job::default(), reader_board).unwrap();
        assert_eq!(record_of(&s).findings, clean.findings);
        let review = a["waivers_to_review"].as_array().unwrap();
        assert!(!review.is_empty(), "{a}");
        let theirs: Vec<&Value> = review.iter().map(|w| &w["finding"]).collect();
        let source = clean.findings.as_ref().unwrap();
        assert!(source.iter().all(|c| !theirs.contains(&&json!(c.id))));
        let judged = super::super::carried::JUDGED.with(|c| c.get());
        let a = update_with(&mut s, &up, None, &Job::default(), reader_board).unwrap();
        assert!(a["waivers_to_review"].is_null(), "said once: {a}");
        assert_eq!(super::super::carried::JUDGED.with(|c| c.get()), judged);
    }

    /// #2334: up to 0.4.0 an update waived the user's vias in pads itself.
    /// The first update by this ryueda drops such a waiver and says so, or,
    /// where the user edited the rules file, keeps it and lists it. The
    /// source's own via's waiver is neither; a dry run answers the same.
    #[test]
    fn a_via_waiver_an_older_import_wrote_is_dropped_or_listed() {
        // The source with a via of its own in a pad (its rules file holds
        // a waiver), and with none (it plans no rules file).
        for (edit, edited) in [(6, false), (6, true), (0, false), (0, true)] {
            EDIT.with(|e| e.set(edit));
            UNCHECKED.with(|u| u.set(true));
            let (_dir, mut s, b) = imported_with(reader_edited);
            let clean = record_of(&s);
            // In R1's pad 1, of its net: the source's own is in pad 2.
            let p = s.project();
            let shapes = crate::board::shapes::build(p, &p.boards[&b]).unwrap();
            let pad = shapes.pads.iter().find(|p| p.reference.ends_with(":R1/1"));
            let net = pad.unwrap().net.clone().unwrap();
            let (_, path, text) = users_files(&s, &b).remove(1);
            let mut via: Value = serde_json::from_str(&text).unwrap();
            via["net"] = json!(net);
            via["at"][0] = json!(4_490_000);
            users(&mut s, path, via.to_string());
            let c = s.board_check(&b).unwrap();
            let f = c
                .findings
                .iter()
                .find(|f| f.code == Code::DrcViaInPad && f.waived.is_none())
                .expect("the user's via in a pad");
            let theirs = f.id.clone();
            // As 0.4.0 left it: its waiver in the rules file, the file's
            // hash and the finding in the record.
            let path = format!("boards/{b}/{}", crate::board::RULES_FILE);
            let mut rules = s.project().boards[&b]
                .rules
                .as_ref()
                .map(|r| r.item.as_ref().unwrap().clone())
                .unwrap_or_default();
            let sources: Vec<String> = rules.waivers.keys().cloned().collect();
            assert_eq!(sources.len(), usize::from(edit == 6));
            let waiver = crate::board::rules::Waiver {
                code: f.code,
                refs: f.refs.clone(),
                reason: "imported from demo.kicad_pcb: KiCad's DRC doesn't judge vias in pads"
                    .into(),
                by: "ryueda import".into(),
                limit: None,
            };
            rules.waivers.insert(theirs.clone(), waiver.clone());
            let text = crate::doc::to_string(
                &rules,
                crate::board::RULES_KIND,
                crate::board::rules::FORMAT,
            );
            let mut old = clean.clone();
            old.ryueda = "0.4.0".into();
            old.findings = Some(super::super::carried::carried_of(&c.findings));
            old.written.insert(path.clone(), hash(text.as_bytes()));
            users(&mut s, path.clone(), text);
            users(
                &mut s,
                "imports/demo.json".into(),
                crate::doc::to_string(&old, KIND, record::FORMAT),
            );
            if edited {
                // A waiver of the user's own.
                let mine = crate::board::rules::Waiver {
                    reason: "mine".into(),
                    by: "me".into(),
                    ..waiver
                };
                rules.waivers.insert("0123456789abcdef".into(), mine);
                let text = crate::doc::to_string(
                    &rules,
                    crate::board::RULES_KIND,
                    crate::board::rules::FORMAT,
                );
                users(&mut s, path.clone(), text);
            }
            let up = |dry_run| UpdateAsk {
                name: "demo".into(),
                dry_run,
                ..UpdateAsk::default()
            };
            let case = format!("source {edit}, edited {edited}");
            let update = |s: &mut Session, dry| {
                update_with(s, &up(dry), None, &Job::default(), reader_edited).unwrap()
            };
            let dry = update(&mut s, true);
            let a = update(&mut s, false);
            let (says, silent) = if edited {
                ("waivers_to_review", "waivers_dropped")
            } else {
                ("waivers_dropped", "waivers_to_review")
            };
            for a in [&dry, &a] {
                let list = a[says].as_array().unwrap_or_else(|| panic!("{case}: {a}"));
                assert_eq!(list.len(), 1, "{case}: {a}");
                assert_eq!(list[0]["finding"], json!(theirs), "{case}: {a}");
                assert_eq!(list[0]["code"], json!("drc_via_in_pad"), "{case}: {a}");
                assert!(a[silent].is_null(), "{case}: {a}");
            }
            let c = s.board_check(&b).unwrap();
            let f = c.findings.iter().find(|f| f.id == theirs).unwrap();
            assert_eq!(f.waived.is_some(), edited, "{case}");
            for id in &sources {
                let f = c.findings.iter().find(|f| f.id == *id).unwrap();
                assert!(f.waived.is_some(), "{case}: the source's stays waived");
            }
            let a = update(&mut s, false);
            assert!(a[says].is_null() && a[silent].is_null(), "said once: {a}");
        }
        EDIT.with(|e| e.set(0));
        UNCHECKED.with(|u| u.set(false));
    }

    #[test]
    fn a_dry_run_writes_nothing_and_answers_the_same() {
        let (_dir, mut s, src) = empty();
        let ask = Ask {
            path: src.clone(),
            dry_run: true,
            ..Ask::default()
        };
        let dry = design_with(&mut s, &ask, None, &Job::default(), reader_at).unwrap();
        assert!(!s.root().join("imports").exists());
        let real = design_with(
            &mut s,
            &Ask {
                dry_run: false,
                ..ask
            },
            None,
            &Job::default(),
            reader_at,
        )
        .unwrap();
        assert_eq!(dry["written"], real["written"]);
    }

    #[test]
    fn progress_steps_a_file_at_a_time_and_faults_are_the_written_files() {
        let (_dir, mut s, src) = empty();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let got = seen.clone();
        let job = Job::new("t", "agent", "import.design", Default::default())
            .unthrottled()
            .with_line(Box::new(move |p: &Value| {
                got.lock().unwrap().push(p.clone())
            }));
        let a = design_with(
            &mut s,
            &Ask {
                path: src,
                ..Ask::default()
            },
            None,
            &job,
            |path, job| {
                let stage = job.begin(Phase::Import, "files", 2);
                stage.step(|| "a".into())?;
                stage.step(|| "b".into())?;
                reader_at(path, job)
            },
        )
        .unwrap();
        let seen = seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|p| p["phase"] == "import" && p["item"] == "b"),
            "{seen:?}"
        );
        // Every fault answered names a file the import wrote.
        for f in a["faults"].as_array().unwrap() {
            let path = f["details"]["path"].as_str().unwrap();
            assert!(
                a["written"].as_array().unwrap().iter().any(|w| w == path),
                "{f}"
            );
        }
    }

    #[test]
    fn a_cancelled_import_writes_nothing() {
        let (_dir, mut s, src) = empty();
        let ask = Ask {
            path: src,
            ..Ask::default()
        };
        let e = design_with(&mut s, &ask, None, &Job::cancelled_at(1), reader_at).unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        assert!(!s.root().join("imports").exists());
    }

    #[test]
    fn a_source_that_isnt_there_is_refused_and_nothing_recorded() {
        let (_dir, mut s, src) = empty();
        let ask = Ask {
            path: src.with_file_name("gone.kicad_pro"),
            ..Ask::default()
        };
        let e = design_with(&mut s, &ask, None, &Job::default(), reader_at).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        assert!(s.project().imports.is_empty());
    }

    #[test]
    fn formats_are_known_by_extension() {
        let (dir, mut s, _) = empty();
        let other = dir.path().join("x.brd");
        std::fs::write(&other, "x").unwrap();
        let e = design_with(
            &mut s,
            &Ask {
                path: other,
                ..Ask::default()
            },
            None,
            &Job::default(),
            reader_at,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::ImportUnsupported);
        assert_eq!(
            relative(Path::new("/a/b/p"), Path::new("/a/b/src/x.kicad_pro")),
            "../src/x.kicad_pro"
        );
        assert_eq!(relative(Path::new("/a/p"), Path::new("/a/p/in/x")), "in/x");
    }

    #[test]
    fn imports_are_listed_shown_checked_and_forgotten() {
        let (dir, mut s) = project_with_record();
        let l = list(&s);
        assert_eq!(l["imports"][0]["name"], "demo");
        assert_eq!(l["imports"][0]["moved"], false);
        assert_eq!(show(&s, Some("demo"), true).unwrap()["moved"], false);
        std::fs::write(dir.path().join("src/demo.kicad_pro"), "{\"x\": 1}").unwrap();
        assert_eq!(list(&s)["imports"][0]["moved"], true);
        let e = show(&s, Some("demo"), true).unwrap_err();
        assert_eq!(e.code, Code::CheckFailed);
        assert_eq!(
            e.details["report"]["files"][0]["path"],
            "../src/demo.kicad_pro"
        );
        assert_eq!(
            show(&s, Some("nope"), false).unwrap_err().code,
            Code::ImportNotFound
        );
        forget(&mut s, "demo", None).unwrap();
        assert!(!s.root().join("imports/demo.json").exists());
        assert_eq!(list(&s)["imports"], json!([]));
        assert_eq!(
            forget(&mut s, "demo", None).unwrap_err().code,
            Code::ImportNotFound
        );
    }
}
