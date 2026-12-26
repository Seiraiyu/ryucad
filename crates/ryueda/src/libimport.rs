//! A library import's write half (stage 0's, shared by `import.kicad` and
//! `import.altium`, ryueda 11.C): the planned objects compared with what
//! the library holds, the ones that differ written with their models (and
//! the models line in `.gitattributes`), the library after judged in
//! memory, and the answer, `import.kicad`'s shape.

use crate::error::{Code, Error, Result};
use crate::fault::{self, Fault};
use crate::id::Id;
use crate::kicad::import::{GITATTRIBUTES, MODELS_LINE, SPICE_LINE};
use crate::library::{self, Library, ObjKind};
use crate::name;
use crate::project::{Project, ref_text, resolve};
use crate::session::{Session, path_of};
use crate::source::join;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

/// Where a model's bytes went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stored {
    /// The library holds them already.
    Held,
    /// A new file.
    Added,
    /// Stored already by this import.
    Again,
}

/// A model's bytes stored once by their BLAKE3: the file the library
/// holds them in (`existing`, BLAKE3 to file name), else one this import
/// already stored (`stored`), else a new `library/models/<stem>.step`
/// (`-2`, `-3` past names `names` holds). Gives the file's name, the
/// BLAKE3 and which it was.
pub fn store_model(
    existing: &BTreeMap<String, String>,
    names: &mut BTreeSet<String>,
    stored: &mut BTreeMap<String, (String, Arc<[u8]>)>,
    bytes: Arc<[u8]>,
    stem: &str,
) -> (String, String, Stored) {
    let blake3 = blake3::hash(&bytes).to_hex().to_string();
    if let Some(name) = existing.get(&blake3) {
        return (name.clone(), blake3, Stored::Held);
    }
    if let Some((name, _)) = stored.get(&blake3) {
        return (name.clone(), blake3, Stored::Again);
    }
    let base = name::readable(stem);
    let fname = std::iter::once(format!("{base}.step"))
        .chain((2u64..).map(|n| format!("{base}-{n}.step")))
        .find(|n| !names.contains(n))
        .expect("some name is free");
    names.insert(fname.clone());
    stored.insert(blake3.clone(), (fname.clone(), bytes));
    (fname, blake3, Stored::Added)
}

/// One object an import writes.
pub struct Planned {
    pub kind: ObjKind,
    pub id: Id,
    pub text: String,
}

/// The answer's lists for one kind of object.
#[derive(Default)]
struct Tally {
    added: Vec<String>,
    updated: Vec<String>,
    unchanged: usize,
}

impl Tally {
    fn json(&self) -> Value {
        let sorted = |v: &[String]| {
            let mut v = v.to_vec();
            v.sort();
            v
        };
        json!({"added": sorted(&self.added), "updated": sorted(&self.updated), "unchanged": self.unchanged})
    }
}

/// A refusal of one item: where it came from, what it was, and why.
pub fn refusal(source: &Path, item: &str, kind: ObjKind, e: &Error) -> Value {
    json!({"source": source.to_string_lossy(), "item": item, "kind": kind.as_str(), "error": e})
}

/// Each written object's faults, by reference, as the library holds it
/// after the import: only objects with any.
fn written_faults(lib: &Library, planned: &[Planned]) -> Value {
    let mut out = Vec::new();
    for pl in planned {
        let faults = match pl.kind {
            ObjKind::Symbol => lib.symbols.get(&pl.id).map(|l| &l.faults),
            ObjKind::Footprint => lib.footprints.get(&pl.id).map(|l| &l.faults),
            ObjKind::Libcomp => lib.components.get(&pl.id).map(|l| &l.faults),
        };
        if let Some(f) = faults.filter(|f| !f.is_empty()) {
            out.push(json!({
                "reference": ref_text(&lib.alias, pl.kind, &pl.id),
                "faults": fault::list(f),
            }));
        }
    }
    Value::Array(out)
}

/// The first error among written objects' faults, as a refusal under
/// its code naming every object's faults (`faults`).
fn first_error(faults: &Value) -> Option<Error> {
    let errors: Vec<&Value> = faults
        .as_array()?
        .iter()
        .flat_map(|o| o["faults"].as_array().into_iter().flatten())
        .filter(|f| f["severity"] == "error")
        .collect();
    let first = errors.first()?;
    let code = serde_json::from_value(first["code"].clone()).unwrap_or(Code::InvalidDocument);
    Some(
        Error::new(
            code,
            format!(
                "the part would add {} library error(s): {}; --allow-findings writes it anyway",
                errors.len(),
                first["message"].as_str().unwrap_or("")
            ),
        )
        .with("faults", faults.clone()),
    )
}

/// What a library import read and planned, for [`finish`].
pub struct Plan {
    /// The library written: `self` or a library project's alias.
    pub alias: String,
    pub planned: Vec<Planned>,
    /// Models by BLAKE3: their file name and bytes.
    pub model_files: BTreeMap<String, (String, Arc<[u8]>)>,
    pub models_added: Vec<String>,
    pub models_reused: usize,
    /// Each model found, where and through which variable (ryueda 22.C):
    /// `{model, from, variable, path}`, in the order found.
    pub models_found: Vec<Value>,
    /// SPICE files for `library/spice/` (KiCad's `Sim.Library`, ryueda
    /// 12.A); `None` for an importer that reads none, whose answer then
    /// has no `spice`.
    pub spice: Option<SpiceWrites>,
    pub notices: Vec<Fault>,
    pub refused: Vec<Value>,
}

/// The SPICE files an import writes into `library/spice/`.
pub struct SpiceWrites {
    /// By BLAKE3: their file name and bytes.
    pub written: BTreeMap<String, (String, Arc<[u8]>)>,
    pub added: Vec<String>,
    /// Library files these bytes already were.
    pub reused: usize,
}

/// What [`finish`] does when the library after holds errors in the
/// written objects.
pub enum Gate {
    /// Write them and report them (an import).
    Write,
    /// Refuse instead, with `findings` (a part made in one call, #1593,
    /// unless `--allow-findings`).
    RefuseErrors,
}

/// Writes the plan's objects that differ from the library's (unless a dry
/// run), with their models and the models line in `.gitattributes`,
/// judges the library after in memory, and answers as `import.kicad`
/// answers. With [`Gate::RefuseErrors`], nothing is written when a
/// written object would hold an error.
pub fn finish(session: &mut Session, plan: Plan, dry_run: bool, gate: &Gate) -> Result<Value> {
    let Plan {
        alias,
        planned,
        model_files,
        mut models_added,
        models_reused,
        mut models_found,
        spice,
        mut notices,
        refused,
    } = plan;
    let p = session.project();
    let lib = p.library(&alias)?;
    // The files that differ from what the library holds.
    let files = session.snapshot();
    // A footprint whose file would change while components this import
    // doesn't write use it is kept, and the import's own goes beside it
    // under a free ID, its components taking that one (#1737).
    let planned = keep_used_footprints(lib, &files, &alias, planned, &mut notices);
    let mut writes: Vec<(String, Arc<[u8]>)> = Vec::new();
    let mut tallies: BTreeMap<ObjKind, Tally> = BTreeMap::new();
    for pl in &planned {
        let path = lib.path(pl.kind, &pl.id);
        let at = ref_text(&alias, pl.kind, &pl.id);
        let t = tallies.entry(pl.kind).or_default();
        match files.get(&path) {
            Some(b) if **b == *pl.text.as_bytes() => t.unchanged += 1,
            Some(_) => {
                t.updated.push(at);
                writes.push((path, pl.text.as_bytes().into()));
            }
            None => {
                t.added.push(at);
                writes.push((path, pl.text.as_bytes().into()));
            }
        }
    }
    let models_dir = join(&join(&lib.base, library::DIR), library::MODELS);
    for (name, bytes) in model_files.values() {
        writes.push((join(&models_dir, name), bytes.clone()));
    }
    let spice_dir = join(&join(&lib.base, library::DIR), library::SPICE);
    let spice_written = spice.as_ref().map_or(0, |s| s.written.len());
    for (name, bytes) in spice.iter().flat_map(|s| s.written.values()) {
        writes.push((join(&spice_dir, name), bytes.clone()));
    }
    let mut lines: Vec<&str> = Vec::new();
    if !model_files.is_empty() {
        lines.push(MODELS_LINE);
    }
    if spice_written > 0 {
        lines.push(SPICE_LINE);
    }
    if !lines.is_empty() {
        let at = join(&lib.base, GITATTRIBUTES);
        let now = std::fs::read_to_string(path_of(session.root(), &at)).unwrap_or_default();
        let missing: Vec<&str> = lines
            .into_iter()
            .filter(|line| !now.lines().any(|l| l.trim() == *line))
            .collect();
        if !missing.is_empty() {
            let mut text = now;
            for line in missing {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(line);
                text.push('\n');
            }
            writes.push((at, text.into_bytes().into()));
        }
    }
    writes.sort_by(|a, b| a.0.cmp(&b.0));
    models_added.sort();

    // What the library holds after, judged in memory: the written
    // objects' faults.
    let mut after_files = files.clone();
    for (path, bytes) in &writes {
        after_files.insert(path.clone(), bytes.clone());
    }
    let aliases = resolve(session.root(), &p.manifest);
    let after = Project::load_from(session.root(), &after_files, &aliases, &*session.pins)?;
    let faults = written_faults(after.library(&alias)?, &planned);
    if matches!(gate, Gate::RefuseErrors)
        && let Some(e) = first_error(&faults)
    {
        return Err(e);
    }

    let written: Vec<&str> = writes.iter().map(|(p, _)| p.as_str()).collect();
    if !dry_run {
        // Through the one write path (ryueda 15.A): logged, and dry when
        // the request is. Judged above by the import's own gate, never
        // again by the write path: a library's errors are reported by its
        // checks, not refused (ryueda 7.F), and 15.A refusing them here
        // stopped KiCad's own libraries importing (#1807).
        crate::write::commit_own_with(
            session,
            &format!("import into {alias}"),
            crate::write::Writes::default(),
            writes.clone(),
        )?;
    }
    // A dry run's is the library's as it is: nothing moved.
    let revision = session.project().library(&alias)?.revision.clone();
    notices.sort_by(|a, b| {
        let key = |f: &Fault| {
            (
                f.error.details.get("path").map(Value::to_string),
                f.error.message.clone(),
            )
        };
        key(a).cmp(&key(b))
    });
    let tally = |k: ObjKind| {
        tallies
            .get(&k)
            .map_or_else(|| Tally::default().json(), Tally::json)
    };
    let mut out = json!({
        "library": alias,
        "dry_run": dry_run,
        "revision": revision,
        "symbols": tally(ObjKind::Symbol),
        "footprints": tally(ObjKind::Footprint),
        "components": tally(ObjKind::Libcomp),
        "models": {"added": models_added, "reused": models_reused},
        "files": written,
        "refused": refused,
        "notices": fault::list(&notices),
        "faults": faults,
    });
    if let Some(s) = spice {
        out["spice"] = json!({"added": s.added, "reused": s.reused});
    }
    if !models_found.is_empty() {
        models_found.sort_by(|a, b| a["model"].to_string().cmp(&b["model"].to_string()));
        out["models"]["found"] = json!(models_found);
    }
    Ok(out)
}

/// [`finish`]'s guard for used footprints: each planned footprint whose
/// file differs from the library's, while a library component this import
/// doesn't write uses the library's, gets a free ID instead (`<id>-2`), and
/// the import's components that name it take the new ID; an
/// `import_footprint_kept` warning says which (#1737). Identical bytes, or
/// a footprint only this import's components use, update in place as
/// before.
fn keep_used_footprints(
    lib: &Library,
    files: &ryu_session::fresh::Files,
    alias: &str,
    mut planned: Vec<Planned>,
    notices: &mut Vec<Fault>,
) -> Vec<Planned> {
    let ours: BTreeSet<Id> = planned
        .iter()
        .filter(|p| p.kind == ObjKind::Libcomp)
        .map(|p| p.id.clone())
        .collect();
    let mut taken: BTreeSet<String> = planned
        .iter()
        .filter(|p| p.kind == ObjKind::Footprint)
        .map(|p| p.id.to_string())
        .collect();
    let mut renamed: BTreeMap<Id, Id> = BTreeMap::new();
    for pl in planned.iter_mut().filter(|p| p.kind == ObjKind::Footprint) {
        let path = lib.path(pl.kind, &pl.id);
        match files.get(&path) {
            Some(b) if **b != *pl.text.as_bytes() => {}
            _ => continue,
        }
        let users: Vec<String> = lib
            .components
            .iter()
            .filter(|(id, _)| !ours.contains(*id))
            .filter(|(_, c)| {
                c.item.as_ref().is_ok_and(|c| {
                    c.footprints
                        .iter()
                        .any(|u| u.footprint.library.is_none() && u.footprint.id == pl.id)
                })
            })
            .map(|(id, _)| ref_text(alias, ObjKind::Libcomp, id))
            .collect();
        if users.is_empty() {
            continue;
        }
        let new = name::free(pl.id.as_str(), |s| {
            taken.contains(s) || lib.footprints.contains_key(s)
        });
        taken.insert(new.to_string());
        let (old_ref, new_ref) = (
            ref_text(alias, ObjKind::Footprint, &pl.id),
            ref_text(alias, ObjKind::Footprint, &new),
        );
        notices.push(
            Fault::warning(
                Code::ImportFootprintKept,
                format!(
                    "{old_ref} differs from the footprint the import brings, and {} use it: kept, and the import's is {new_ref}",
                    users.join(", ")
                ),
            )
            .with("footprint", &old_ref)
            .with("kept_as", &new_ref)
            .with("components", &users),
        );
        renamed.insert(pl.id.clone(), new.clone());
        pl.id = new;
    }
    if renamed.is_empty() {
        return planned;
    }
    for pl in planned.iter_mut().filter(|p| p.kind == ObjKind::Libcomp) {
        let mut v: Value = serde_json::from_str(&pl.text).expect("planned as JSON");
        let mut changed = false;
        if let Some(uses) = v.get_mut("footprints").and_then(Value::as_array_mut) {
            for u in uses {
                let f = &mut u["footprint"];
                if f.get("library").is_none()
                    && let Some(new) = f["id"].as_str().and_then(|id| renamed.get(id))
                {
                    f["id"] = json!(new.as_str());
                    changed = true;
                }
            }
        }
        if changed {
            pl.text = crate::canonical::to_string(&v);
        }
    }
    planned
}
