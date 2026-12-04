//! The writer: an import model into ryueda's files. Library items take
//! stage 0's readable IDs (an equal item already held is reused, a
//! different one takes the next free `-n`); design and board objects take
//! IDs derived from the import's name and their source identity
//! ([`super::ident`]). The plan is judged by the caller as one write
//! ([`crate::write::commit_with`]), its STEP models as blobs.

use super::ident::derived;
use super::model::{Import, Key, Note};
use super::record::Options;
use crate::doc;
use crate::error::{Code, Error, Result};
use crate::footprint::{self, Model, StepModel};
use crate::id::Id;
use crate::kicad::import::{MODELS_LINE, Stored, store_model};
use crate::libcomp::{self, LibRef, Use};
use crate::library::{self, Library, ObjKind};
use crate::name;
use crate::project::{Project, SELF};
use crate::source::join;
use crate::symbol;
use crate::write::Writes;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// What an import writes, and what it called everything.
#[derive(Clone, Debug, Default)]
pub struct Planned {
    pub writes: Writes,
    /// STEP models: written first, judged with the writes.
    pub blobs: Vec<(String, Arc<[u8]>)>,
    /// Library items' IDs by their model keys.
    pub symbols: BTreeMap<String, Id>,
    pub footprints: BTreeMap<String, Id>,
    pub components: BTreeMap<String, Id>,
    /// Design and board objects' IDs by their model keys.
    pub objects: BTreeMap<Key, Id>,
    /// Library items by kind: added, reused unchanged.
    pub tally: BTreeMap<&'static str, (Vec<String>, usize)>,
    pub models: (Vec<String>, usize),
    pub notes: Vec<Note>,
}

/// The ID of a design or board object.
pub fn id_of(name: &Id, key: &Key) -> Id {
    derived(name.as_str(), key.kind, &key.key)
}

/// The plan of `m` imported as `name` into project `p`'s own library and
/// designs. Nothing is judged here: the caller commits the plan.
pub fn plan(p: &Project, name: &Id, m: &Import, opts: &Options) -> Result<Planned> {
    let _ = opts;
    let lib = p.library(SELF)?;
    let mut out = Planned::default();
    plan_library(lib, m, &mut out)?;
    Ok(out)
}

/// One kind of library item: each by the stage 0 ID of its key, reused
/// when the library holds it equal, else the next free `-n`.
fn place_items<T>(
    kind: ObjKind,
    held: &BTreeMap<Id, crate::library::Loaded<T>>,
    items: Vec<(String, String)>,
    lib: &Library,
    out: &mut Planned,
) -> BTreeMap<String, Id> {
    let mut ids = BTreeMap::new();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let label = kind.as_str();
    for (key, text) in items {
        let base = name::readable(&key);
        let mut differs = false;
        let mut found = None;
        for candidate in
            std::iter::once(base.clone()).chain((2u64..).map(|n| format!("{base}-{n}")))
        {
            if taken.contains(&candidate) {
                continue;
            }
            let id = Id::parse(&candidate, "library object").expect("readable IDs are IDs");
            if !held.contains_key(&id) {
                found = Some((id, true));
                break;
            }
            if held_text(lib, kind, &id).as_deref() == Some(text.as_str()) {
                found = Some((id, false));
                break;
            }
            differs = true;
        }
        let (id, write) = found.expect("some ID is free");
        if differs {
            out.notes.push(
                Note::warning(
                    Code::ImportSymbolDiffers,
                    "library",
                    &key,
                    &format!(
                        "the library's {base} is drawn differently; imported as {id}"
                    ),
                )
                .with("id", id.as_str()),
            );
        }
        taken.insert(id.to_string());
        let entry = out.tally.entry(label).or_default();
        if write {
            entry.0.push(id.to_string());
            out.writes.0.push((lib.path(kind, &id), Some(text)));
        } else {
            entry.1 += 1;
        }
        ids.insert(key, id);
    }
    ids
}

/// An item's canonical text as the library holds it, if it reads.
fn held_text(lib: &Library, kind: ObjKind, id: &Id) -> Option<String> {
    match kind {
        ObjKind::Symbol => {
            let s = lib.symbols.get(id)?.item.as_ref().ok()?;
            Some(doc::to_string(s, symbol::KIND, symbol::format_of(s)))
        }
        ObjKind::Footprint => {
            let f = lib.footprints.get(id)?.item.as_ref().ok()?;
            Some(doc::to_string(f, footprint::KIND, footprint::FORMAT))
        }
        ObjKind::Libcomp => {
            let c = lib.components.get(id)?.item.as_ref().ok()?;
            Some(doc::to_string(c, libcomp::KIND, libcomp::format_of(c)))
        }
    }
}

fn plan_library(lib: &Library, m: &Import, out: &mut Planned) -> Result<()> {
    // Symbols.
    let items: Vec<(String, String)> = m
        .library
        .symbols
        .iter()
        .map(|(k, s)| (k.clone(), doc::to_string(s, symbol::KIND, symbol::format_of(s))))
        .collect();
    out.symbols = place_items(ObjKind::Symbol, &lib.symbols, items, lib, out);
    // Models, stored once by their bytes; then the footprints naming them.
    let existing: BTreeMap<String, String> = lib
        .models
        .iter()
        .map(|(file, mf)| (mf.blake3.clone(), file.clone()))
        .collect();
    let mut names: BTreeSet<String> = lib.models.keys().cloned().collect();
    let mut stored: BTreeMap<String, (String, Arc<[u8]>)> = BTreeMap::new();
    let mut fps = Vec::new();
    for (key, lf) in &m.library.footprints {
        let mut f = lf.footprint.clone();
        if f.models.len() != lf.models.len() {
            return Err(Error::new(
                Code::Internal,
                format!("footprint {key}: {} models placed, {} read", f.models.len(), lf.models.len()),
            ));
        }
        for (placed, (bytes, from)) in f.models.iter_mut().zip(&lf.models) {
            let stem = std::path::Path::new(from)
                .file_stem()
                .and_then(|x| x.to_str())
                .unwrap_or("model");
            let (file, blake3, how) = store_model(&existing, &mut names, &mut stored, bytes.clone(), stem);
            match how {
                Stored::Held => out.models.1 += 1,
                Stored::Added => out.models.0.push(file.clone()),
                Stored::Again => {}
            }
            placed.model = Model::Step(StepModel {
                path: format!("library/models/{file}"),
                blake3,
            });
        }
        fps.push((key.clone(), doc::to_string(&f, footprint::KIND, footprint::FORMAT)));
    }
    out.footprints = place_items(ObjKind::Footprint, &lib.footprints, fps, lib, out);
    let models_dir = join(&join(&lib.base, library::DIR), library::MODELS);
    for (file, bytes) in stored.into_values() {
        out.blobs.push((join(&models_dir, &file), bytes));
    }
    out.models.0.sort();
    // Library components, their symbol and footprints by the IDs above.
    let mut comps = Vec::new();
    for (key, spec) in &m.library.components {
        let sym = out.symbols.get(&spec.symbol).ok_or_else(|| {
            Error::new(Code::Internal, format!("component {key} names no imported symbol {}", spec.symbol))
        })?;
        let mut c = spec.fields.clone();
        c.symbol = LibRef::local(sym.clone());
        c.footprints = spec
            .footprints
            .iter()
            .filter_map(|f| out.footprints.get(f))
            .map(|id| Use {
                footprint: LibRef::local(id.clone()),
                pins: BTreeMap::new(),
            })
            .collect();
        comps.push((key.clone(), doc::to_string(&c, libcomp::KIND, libcomp::format_of(&c))));
    }
    out.components = place_items(ObjKind::Libcomp, &lib.components, comps, lib, out);
    Ok(())
}

/// The `.gitattributes` line that keeps model files byte for byte, if the
/// plan stores models and the project lacks it.
pub fn models_line(attributes: Option<&str>, out: &Planned) -> Option<String> {
    if out.blobs.is_empty() {
        return None;
    }
    let now = attributes.unwrap_or_default();
    if now.lines().any(|l| l.trim() == MODELS_LINE) {
        return None;
    }
    let mut text = now.to_owned();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(MODELS_LINE);
    text.push('\n');
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::model::{LibFootprint, SourceKind};

    fn id(s: &str) -> Id {
        Id::parse(s, "import").unwrap()
    }

    fn project() -> (tempfile::TempDir, crate::session::Session) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let s = crate::session::Session::open(&root).unwrap();
        (dir, s)
    }

    fn with_resistor() -> Import {
        let mut m = Import::new(SourceKind::Kicad);
        m.library
            .symbols
            .insert("Device R".into(), crate::symbol::tests::resistor());
        m
    }

    #[test]
    fn library_items_take_stage_0s_ids_and_differing_copies_the_next() {
        let (_dir, mut s) = project();
        let m = with_resistor();
        let p = plan(s.project(), &id("demo"), &m, &Options::default()).unwrap();
        assert!(p.writes.paths().contains(&"library/symbols/device_r.json"));
        crate::write::commit(&mut s, "t", p.writes).unwrap();
        // Again: held equal, so reused and not written.
        let p = plan(s.project(), &id("demo"), &m, &Options::default()).unwrap();
        assert!(p.writes.0.is_empty());
        assert_eq!(p.symbols["Device R"].as_str(), "device_r");
        assert_eq!(p.tally["symbol"].1, 1);
        // Drawn differently: the next free ID, noted.
        let mut other = m.clone();
        let sym = other.library.symbols.get_mut("Device R").unwrap();
        sym.name = "R2".into();
        let p = plan(s.project(), &id("demo"), &other, &Options::default()).unwrap();
        assert!(p.writes.paths().contains(&"library/symbols/device_r-2.json"));
        let n = p
            .notes
            .iter()
            .find(|n| n.0.error.code == Code::ImportSymbolDiffers)
            .unwrap();
        assert_eq!(n.0.error.details["id"], "device_r-2");
    }

    #[test]
    fn models_are_stored_once_by_their_bytes() {
        let (_dir, mut s) = project();
        let step: Arc<[u8]> = Arc::from(crate::library::tests::STEP);
        let mut m = Import::new(SourceKind::Kicad);
        for name in ["Lib A", "Lib B"] {
            let mut f = crate::footprint::tests::r0402();
            f.name = name.into();
            m.library.footprints.insert(
                name.into(),
                LibFootprint {
                    footprint: f,
                    models: vec![(step.clone(), "/x/R_0402.step".into())],
                },
            );
        }
        let p = plan(s.project(), &id("demo"), &m, &Options::default()).unwrap();
        assert_eq!(p.blobs.len(), 1);
        assert_eq!(p.blobs[0].0, "library/models/r_0402.step");
        assert_eq!(p.models.0, ["r_0402.step"]);
        crate::write::commit_with(&mut s, "t", p.writes, p.blobs).unwrap();
        // Held now: no blob again.
        let p = plan(s.project(), &id("demo"), &m, &Options::default()).unwrap();
        assert!(p.blobs.is_empty());
        assert_eq!(p.models.1, 2);
    }
}
