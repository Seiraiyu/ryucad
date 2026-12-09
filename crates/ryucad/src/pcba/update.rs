//! `import --update` of a PCBA document (ryueda 9.B, design 1037): the
//! assembly follows the new document by occurrence. A placed part's
//! instances keep their IDs and take their new poses; new occurrences
//! get new instances; vanished and newly DNP ones are deleted unless a
//! mate or pattern reads them, then kept and warned
//! `import_usage_missing`. The board blank reads the new bytes; new
//! models make new parts, and model parts no longer placed are kept
//! (deleting a part is never automatic).

use super::plan::{self as pplan, ModelPart};
use crate::doc::assembly::Instance;
use crate::doc::files::{Feature, PartKind};
use crate::doc::id::Id;
use crate::doc::import::FileRef;
use crate::doc::project::{ImportFile, PDM_CONFIG, Project};
use crate::error::{Code, Error, Result};
use crate::import::Ask;
use crate::import::plan::{self, Planned};
use ryu_mcad as mcad;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// What the project holds of the PCBA document at `target`: its board
/// part and blank, its assembly, and each placed occurrence's instances
/// in list order.
struct Held {
    board: Id,
    blank: Id,
    asm: Id,
    board_instance: Id,
    placed: BTreeMap<String, Vec<Id>>,
}

fn held(project: &Project, target: &str) -> Result<Held> {
    let mut board = None;
    for (pid, p) in &project.parts {
        for fid in p.order() {
            if let Some(Ok(Feature::BoardBlank(b))) = p.features.get(fid)
                && b.file.path == target
            {
                board = Some((pid.clone(), fid.clone()));
            }
        }
    }
    let Some((board, blank)) = board else {
        return Err(Error::new(
            Code::NotFound,
            format!("no board blank reads {target}: the project has no PCBA made from it"),
        )
        .with("path", target));
    };
    for (pid, p) in &project.parts {
        let mut board_instance = None;
        let mut placed: BTreeMap<String, Vec<Id>> = BTreeMap::new();
        for fid in p.order() {
            let Some(Ok(Feature::Instance(i))) = p.features.get(fid) else {
                continue;
            };
            match &i.pcba {
                Some(u) if u.file == target => placed
                    .entry(u.occurrence.clone())
                    .or_default()
                    .push(fid.clone()),
                None if i.part == board && board_instance.is_none() => {
                    board_instance = Some(fid.clone())
                }
                _ => {}
            }
        }
        if let Some(bi) = board_instance {
            return Ok(Held {
                board,
                blank,
                asm: pid.clone(),
                board_instance: bi,
                placed,
            });
        }
    }
    Err(Error::new(
        Code::NotFound,
        format!("no assembly places {board}, the board of {target}"),
    )
    .with("path", target))
}

/// The model part each placed model's BLAKE3 already has: the part its
/// instance places, when that part's import features read a file of
/// that BLAKE3.
fn existing_models(project: &Project, asm: &Id, target: &str) -> BTreeMap<String, Id> {
    let mut out = BTreeMap::new();
    let Some(p) = project.parts.get(asm) else {
        return out;
    };
    for fid in p.order() {
        let Some(Ok(Feature::Instance(i))) = p.features.get(fid) else {
            continue;
        };
        if !i.pcba.as_ref().is_some_and(|u| u.file == target) {
            continue;
        }
        let Some(part) = project.parts.get(&i.part) else {
            continue;
        };
        for f in part.features.values().flatten() {
            if let Feature::Import(im) = f
                && let Some(file) = project.imports.get(&im.file.path)
            {
                out.entry(file.blake3.clone())
                    .or_insert_with(|| i.part.clone());
            }
        }
    }
    out
}

/// An update planned: what it writes and answers.
pub(crate) struct Updated {
    doc: mcad::Pcba,
    models: BTreeMap<String, ModelPart>,
    planned: Vec<Planned>,
    pub(crate) writes: plan::Writes,
    head: Value,
    warnings: Vec<Value>,
    vanished: Vec<String>,
    kept: Vec<Value>,
}

/// The update of the project's PCBA document `target` to `bytes`, whose
/// models are beside it in `dir` or already among the project's imports.
pub(crate) fn plan_update(
    project: &Project,
    path: &str,
    dir: &Path,
    target: &str,
    bytes: Vec<u8>,
) -> Result<Updated> {
    let root = project.root.clone();
    let doc = super::blank::read(&bytes, path)?;
    let file = ImportFile::new(bytes);
    let target = target.to_owned();
    let old = project.imports.get(&target).cloned().ok_or_else(|| {
        Error::new(
            Code::NotFound,
            format!("{target} isn't a file the project has imported"),
        )
        .with("path", &target)
    })?;
    let h = held(project, &target)?;
    let existing = existing_models(project, &h.asm, &target);
    let mut models: BTreeMap<String, ModelPart> =
        pplan::models_of(project, &root, &doc, dir, path, &existing)?;
    let pdm = root.join(PDM_CONFIG).is_file();
    let (mut planned, empty) = pplan::plan_models(&doc, &mut models, pdm)?;
    // The board reads the new bytes.
    planned.push(Planned {
        part: h.board.clone(),
        new: false,
        kind: PartKind::Part,
        definition: None,
        features: vec![(
            h.blank.clone(),
            Feature::BoardBlank(crate::doc::blank::BoardBlank {
                file: FileRef {
                    path: target.clone(),
                    blake3: file.blake3.clone(),
                },
            }),
        )],
        removed: vec![],
        properties: BTreeMap::new(),
        props_of: None,
    });
    // The assembly, matched by occurrence and model index.
    let asm = project.part(&h.asm)?;
    let (fresh, dnp, scaled) = pplan::instances(&doc, &target, &h.board, &models);
    let mut warnings: Vec<Value> = empty.into_iter().chain(scaled).collect();
    let mut features: Vec<(Id, Feature)> = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut taken: Vec<String> = Vec::new();
    for (fid, f) in fresh {
        let Feature::Instance(new) = f else { continue };
        let Some(u) = &new.pcba else {
            // The board's own instance: its frame's pose.
            features.push((
                h.board_instance.clone(),
                keep_flags(asm, &h.board_instance, new),
            ));
            continue;
        };
        let n = seen.entry(u.occurrence.clone()).or_default();
        let old_fid = h.placed.get(&u.occurrence).and_then(|v| v.get(*n)).cloned();
        *n += 1;
        let id = match old_fid {
            Some(o) => o,
            None => crate::import::free(&fid, |s| {
                Id::parse(s, "feature").is_ok_and(|x| asm.features.contains_key(&x))
                    || taken.iter().any(|t| t == s)
            }),
        };
        taken.push(id.to_string());
        features.push((id.clone(), keep_flags(asm, &id, new)));
    }
    // Instances no longer placed: deleted, or kept when something reads them.
    let mut removed = Vec::new();
    let mut vanished = Vec::new();
    let mut kept = Vec::new();
    for (occ, fids) in &h.placed {
        for fid in fids {
            if features.iter().any(|(f, _)| f == fid) {
                continue;
            }
            if !vanished.contains(occ) {
                vanished.push(occ.clone());
            }
            if crate::graph::dependents(asm, fid).is_empty() {
                removed.push(fid.clone());
            } else {
                kept.push(json!({"part": h.asm, "instance": fid}));
                warnings.push(json!({
                    "code": "import_usage_missing",
                    "feature": fid,
                    "occurrence": occ,
                    "file": target,
                    "message": format!(
                        "instance {fid} places {occ}, which {target} no longer places fitted; a mate or pattern reads it, so it was kept"
                    ),
                }));
            }
        }
    }
    // Only what changes is written.
    features.retain(|(fid, f)| asm.features.get(fid).and_then(|x| x.as_ref().ok()) != Some(f));
    planned.push(Planned {
        part: h.asm.clone(),
        new: false,
        kind: PartKind::Assembly,
        definition: None,
        features,
        removed,
        properties: BTreeMap::new(),
        props_of: None,
    });
    if let Some(board) = planned.iter_mut().find(|pl| pl.part == h.board) {
        board.features.retain(|(fid, f)| {
            project
                .parts
                .get(&h.board)
                .and_then(|p| p.features.get(fid))
                .and_then(|x| x.as_ref().ok())
                != Some(f)
        });
    }
    planned.retain(|pl| pl.new || !pl.features.is_empty() || !pl.removed.is_empty());
    let mut writes = plan::writes(project, &planned)?;
    if old.blake3 != file.blake3 {
        writes.insert(target.clone(), Some(file.bytes.to_vec()));
    }
    for m in models.values().filter(|m| !m.reused) {
        writes.insert(m.stored.clone(), Some(m.file.bytes.to_vec()));
    }
    let head = json!({
        "document": {"path": target, "blake3": file.blake3, "from": old.blake3},
        "assembly": h.asm,
        "board": h.board,
        "models": models.values().map(|m| json!({"part": m.part, "file": m.stored, "created": m.made})).collect::<Vec<_>>(),
        "dnp": dnp,
    });
    Ok(Updated {
        doc,
        models,
        planned,
        writes,
        head,
        warnings,
        vanished,
        kept,
    })
}

/// `import --update <target>` from a PCBA document at `source`.
pub fn update(
    session: &mut crate::session::Session,
    ask: &Ask,
    source: &Path,
    target: String,
    bytes: Vec<u8>,
) -> Result<Value> {
    let root = session.root().to_path_buf();
    let dir = source.parent().unwrap_or(Path::new("."));
    let Updated {
        doc,
        models,
        planned,
        writes,
        head,
        warnings,
        vanished,
        kept,
    } = plan_update(session.project(), &ask.path, dir, &target, bytes)?;
    let extra = |mut v: Value| {
        v["update"] = json!(true);
        if !vanished.is_empty() {
            v["vanished"] = json!(vanished);
        }
        if !kept.is_empty() {
            v["kept"] = json!(kept);
        }
        v
    };
    if ask.dry_run {
        let mut s = session.proposed(&writes)?;
        let parts = crate::import::report_parts(&mut s, None, &planned)?;
        let heights = pplan::heights(&mut s, &doc, &models)?;
        return Ok(extra(pplan::answer(head, parts, heights, warnings, true)));
    }
    session.job().check()?;
    session.job().writing();
    plan::apply(&root, &writes)?;
    session.reload()?;
    let parts = crate::import::report_parts(session, None, &planned)?;
    let heights = pplan::heights(session, &doc, &models)?;
    Ok(extra(pplan::answer(head, parts, heights, warnings, false)))
}

/// `new` as the instance `fid` of `asm` should be written: an instance
/// made fixed by the import that was freed by hand stays free, so a
/// mate on it still holds.
fn keep_flags(asm: &crate::doc::project::Part, fid: &Id, mut new: Instance) -> Feature {
    if let Some(Ok(Feature::Instance(old))) = asm.features.get(fid) {
        new.fixed = old.fixed;
    }
    Feature::Instance(new)
}

/// Doctor's repair of a PCBA document replaced by hand: the update to
/// the bytes now in place, its models found among the project's
/// imports; `None` when those bytes can't be planned.
pub fn update_in_place(root: &Path, path: &str) -> Result<Option<plan::Writes>> {
    let project = Project::load(root)?;
    let Some(file) = project.imports.get(path) else {
        return Ok(None);
    };
    let bytes = file.bytes.to_vec();
    match plan_update(&project, path, root, path, bytes) {
        Ok(u) => Ok(Some(u.writes)),
        Err(_) => Ok(None),
    }
}
