//! `import.altium` (design 1145, ryueda 11.C): Altium's `.SchLib`,
//! `.PcbLib` and `.IntLib` files into this project's library, or with
//! `into` a library project's, with stage 0's semantics: every file read,
//! every ID worked out and every object checked before anything is
//! written; IDs from the library's file name and the item's (`name::free`),
//! so importing again finds the same objects; nothing deleted. The write
//! is `libimport`'s, `import.kicad`'s.

use super::intlib;
use super::pcblib::{self, Mechanical, Noted, PcbLib};
use super::schlib::{self, SchLib};
use super::units::Rounding;
use crate::doc;
use crate::error::{Code, Error, Result};
use crate::fault::{self, Fault};
use crate::footprint::{self, Model, Placed, StepModel};
use crate::id::Id;
use crate::libcomp::{self, LibRef, Use};
use crate::libimport::{Plan, Planned, Stored, refusal, store_model};
use crate::library::ObjKind;
use crate::name;
use crate::project::SELF;
use crate::server::check_revision;
use crate::session::Session;
use crate::symbol;
use rayon::prelude::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What `import.altium` is asked to read, every path absolute.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// `.SchLib`, `.PcbLib` and `.IntLib` files.
    pub paths: Vec<PathBuf>,
    /// The library to write: this project's (`None`) or an alias's.
    pub into: Option<String>,
    /// Mechanical layers named (question 1675): `15` → `courtyard`.
    pub mechanical: Mechanical,
    pub dry_run: bool,
}

/// One library read: its file, the name its IDs take, and what it holds.
enum Lib {
    Sch(PathBuf, String, SchLib),
    Pcb(PathBuf, String, PcbLib),
}

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A file's stem: its name less its extension.
fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The libraries `path` holds.
fn read(path: &Path) -> Result<Vec<Lib>> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, &e))?;
    let s = stem(path);
    let p = path.to_path_buf();
    Ok(match ext.as_str() {
        "schlib" => vec![Lib::Sch(
            p,
            s,
            schlib::read(&bytes).map_err(|b| b.error(path))?,
        )],
        "pcblib" => vec![Lib::Pcb(
            p,
            s,
            pcblib::read(&bytes).map_err(|b| b.error(path))?,
        )],
        "intlib" => {
            let l = intlib::read(&bytes).map_err(|b| b.error(path))?;
            let mut out: Vec<Lib> = l
                .schlibs
                .into_iter()
                .map(|x| Lib::Sch(p.clone(), s.clone(), x))
                .collect();
            out.extend(
                l.pcblibs
                    .into_iter()
                    .map(|x| Lib::Pcb(p.clone(), s.clone(), x)),
            );
            out
        }
        _ => unreachable!("classified"),
    })
}

/// Each path judged: there, and an Altium library by its extension.
fn classify(paths: &[PathBuf]) -> Result<()> {
    for p in paths {
        if !p.exists() {
            return Err(
                Error::new(Code::NotFound, format!("{} isn't there", p.display())).with("path", p),
            );
        }
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "schlib" | "pcblib" | "intlib") || p.is_dir() {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "{} isn't an Altium library: import altium reads .SchLib, .PcbLib and .IntLib files",
                    p.display()
                ),
            )
            .with("path", p));
        }
    }
    Ok(())
}

fn id_for(lib: &str, item: &str, taken: &mut BTreeSet<String>) -> Id {
    let text = if lib.is_empty() {
        item.to_owned()
    } else {
        format!("{lib} {item}")
    };
    let id = name::free(&text, |s| taken.contains(s));
    taken.insert(id.to_string());
    id
}

/// What one file's mapping noted, gathered for its notices.
#[derive(Default)]
struct FileNotes {
    rounding: Rounding,
    assumed: usize,
    display_modes: usize,
    graphics: BTreeMap<&'static str, usize>,
    ignored: BTreeSet<String>,
    sim: Vec<String>,
    noted: Noted,
    models_skipped: Vec<String>,
    unresolved: BTreeSet<String>,
}

impl FileNotes {
    fn faults(&self, path: &str) -> Vec<Fault> {
        let mut out = Vec::new();
        let r = self.rounding;
        if r.count > 0 {
            out.push(
                Fault::warning(
                    Code::ImportRounded,
                    format!(
                        "{path}: {} lengths rounded to a whole nanometre, the largest by {} pm",
                        r.count, r.largest_pm
                    ),
                )
                .with("count", r.count)
                .with("largest_pm", r.largest_pm),
            );
        }
        if self.assumed > 0 {
            out.push(
                Fault::warning(
                    Code::ImportCodepageAssumed,
                    format!(
                        "{path}: {} values outside ASCII read as Windows-1252; the file names no code page",
                        self.assumed
                    ),
                )
                .with("count", self.assumed),
            );
        }
        if self.display_modes > 0 {
            out.push(
                Fault::warning(
                    Code::ImportDemorganDropped,
                    format!(
                        "{path}: {} pieces of alternate display modes dropped",
                        self.display_modes
                    ),
                )
                .with("count", self.display_modes),
            );
        }
        if !self.graphics.is_empty() {
            let list: Vec<String> = self
                .graphics
                .iter()
                .map(|(k, n)| format!("{k} {n}"))
                .collect();
            out.push(
                Fault::warning(
                    Code::ImportDropped,
                    format!(
                        "{path}: graphics ryueda's symbols can't draw left out: {}",
                        list.join(", ")
                    ),
                )
                .with("item", list.join(", "))
                .with("reason", "graphic"),
            );
        }
        if self.noted.holes > 0 {
            out.push(
                Fault::warning(
                    Code::ImportDropped,
                    format!(
                        "{path}: {} holes in footprint regions left out",
                        self.noted.holes
                    ),
                )
                .with("reason", "region_hole"),
            );
        }
        let ignored: BTreeSet<&String> = self.ignored.iter().chain(&self.noted.ignored).collect();
        if !ignored.is_empty() {
            let list: Vec<&str> = ignored.iter().map(|s| s.as_str()).collect();
            out.push(
                Fault::warning(
                    Code::ImportIgnored,
                    format!("{path}: ryueda has no place for {}", list.join(", ")),
                )
                .with("fields", &list),
            );
        }
        if !self.noted.unmapped.is_empty() {
            let list: Vec<String> = self.noted.unmapped.keys().map(u8::to_string).collect();
            out.push(
                Fault::warning(
                    Code::ImportLayerUnmapped,
                    format!(
                        "{path}: Altium layers {} have no ryueda equivalent; what is on them is left out",
                        list.join(", ")
                    ),
                )
                .with("layers", &list),
            );
        }
        if !self.sim.is_empty() {
            out.push(
                Fault::warning(
                    Code::ImportSimModelDropped,
                    format!(
                        "{path}: simulation models of {} aren't imported: Altium keeps them in model files the library doesn't hold",
                        self.sim.join(", ")
                    ),
                )
                .with("item", self.sim.join(", "))
                .with("models", &self.sim)
                .with("reason", "no_model_file"),
            );
        }
        if !self.models_skipped.is_empty() {
            out.push(
                Fault::warning(
                    Code::ImportModelSkipped,
                    format!(
                        "{path}: models {} aren't embedded STEP, or don't inflate",
                        self.models_skipped.join(", ")
                    ),
                )
                .with("models", &self.models_skipped),
            );
        }
        if !self.unresolved.is_empty() {
            let list: Vec<&String> = self.unresolved.iter().collect();
            out.push(
                Fault::warning(
                    Code::ImportUnresolved,
                    format!(
                        "{path}: footprints {} aren't among those imported or in the library, or are named twice",
                        list.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                    ),
                )
                .with("kind", "footprint")
                .with("footprints", &list),
            );
        }
        out.into_iter().map(|f| f.with("path", path)).collect()
    }
}

/// `import.altium`.
pub fn import(session: &mut Session, opts: &Options, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    let alias = opts.into.clone().unwrap_or_else(|| SELF.to_owned());
    let lib = p.library(&alias)?;
    check_revision(&format!("library {alias}"), &lib.revision, expected)?;
    classify(&opts.paths)?;
    let mut paths = opts.paths.clone();
    paths.sort();
    paths.dedup();
    let libs: Vec<Lib> = paths
        .par_iter()
        .map(|p| read(p))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    let mut notes: BTreeMap<PathBuf, FileNotes> = BTreeMap::new();
    let mut refused: Vec<Value> = Vec::new();
    let mut planned: Vec<Planned> = Vec::new();

    // Footprints, in the order of their libraries' and their own names.
    let mut fps: Vec<(&String, &PathBuf, &PcbLib, &pcblib::Raw)> = Vec::new();
    for l in &libs {
        if let Lib::Pcb(path, s, pl) = l {
            notes.entry(path.clone()).or_default().assumed += pl.text.assumed;
            fps.extend(pl.footprints.iter().map(|f| (s, path, pl, f)));
        }
    }
    fps.sort_by(|a, b| (a.0, &a.3.name).cmp(&(b.0, &b.3.name)));
    let existing_models: BTreeMap<String, String> = lib
        .models
        .iter()
        .map(|(file, m)| (m.blake3.clone(), file.clone()))
        .collect();
    let mut model_files: BTreeMap<String, (String, Arc<[u8]>)> = BTreeMap::new();
    let mut model_names: BTreeSet<String> = lib.models.keys().cloned().collect();
    let mut models_added: Vec<String> = Vec::new();
    let mut models_reused = 0usize;
    let mut fp_taken = BTreeSet::new();
    // Footprints by their Altium name: the ID, or `None` when two
    // libraries name one.
    let mut by_name: BTreeMap<String, Option<Id>> = BTreeMap::new();
    for (s, path, pl, raw) in &fps {
        let id = id_for(s, &raw.name, &mut fp_taken);
        let n = notes.entry((*path).clone()).or_default();
        let mapped = pcblib::to_footprint(raw, &opts.mechanical, &mut n.rounding, &mut n.noted);
        let (mut f, bodies) = match mapped {
            Ok(x) => x,
            Err(e) => {
                refused.push(refusal(path, &raw.name, ObjKind::Footprint, &e));
                continue;
            }
        };
        let errors: Vec<Fault> = f.check().into_iter().filter(Fault::is_error).collect();
        if let Some(first) = errors.first() {
            let e = first.error.clone().with("faults", fault::list(&errors));
            refused.push(refusal(path, &raw.name, ObjKind::Footprint, &e));
            continue;
        }
        for b in bodies
            .iter()
            .filter(|b| b.embedded && !b.model_id.is_empty())
        {
            let Some(bytes) = pl.model_bytes(&b.model_id) else {
                n.models_skipped.push(b.model_id.clone());
                continue;
            };
            let Ok(bytes) = bytes else {
                n.models_skipped.push(b.model_id.clone());
                continue;
            };
            let name = pl
                .models
                .get(&b.model_id.to_ascii_uppercase())
                .map(|m| m.name.clone())
                .unwrap_or_default();
            let model_stem = Path::new(&name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| raw.name.clone());
            let (stored, blake3, how) = store_model(
                &existing_models,
                &mut model_names,
                &mut model_files,
                bytes.into(),
                &model_stem,
            );
            match how {
                Stored::Held => models_reused += 1,
                Stored::Added => models_added.push(stored.clone()),
                Stored::Again => {}
            }
            f.models.push(Placed {
                model: Model::Step(StepModel {
                    path: format!("library/models/{stored}"),
                    blake3,
                }),
                offset_nm: b.offset_nm,
                rotation_mdeg: b.rotation_mdeg,
                scale_ppm: [1_000_000; 3],
            });
        }
        by_name
            .entry(raw.name.clone())
            .and_modify(|v| *v = None)
            .or_insert_with(|| Some(id.clone()));
        planned.push(Planned {
            kind: ObjKind::Footprint,
            text: doc::to_string(&f, footprint::KIND, footprint::format_of(&f)),
            id,
        });
    }

    // Symbols and their library components.
    let mut comps: Vec<(&String, &PathBuf, &SchLib, &schlib::Component)> = Vec::new();
    for l in &libs {
        if let Lib::Sch(path, s, sl) = l {
            notes.entry(path.clone()).or_default().assumed += sl.text.assumed;
            comps.extend(sl.components.iter().map(|c| (s, path, sl, c)));
        }
    }
    comps.sort_by(|a, b| (a.0, &a.3.lib_ref).cmp(&(b.0, &b.3.lib_ref)));
    // Every component's IDs are taken before any is mapped, so a refused
    // one keeps its own and a sibling's never moves when it's fixed.
    let mut sym_taken = BTreeSet::new();
    let mut comp_taken = BTreeSet::new();
    let ids: Vec<(Id, Vec<Id>)> = comps
        .iter()
        .map(|(s, _, _, c)| {
            let sid = id_for(s, &c.lib_ref, &mut sym_taken);
            let cids = std::iter::once(&c.lib_ref)
                .chain(&c.aliases)
                .map(|name| id_for(s, name, &mut comp_taken))
                .collect();
            (sid, cids)
        })
        .collect();
    for ((_, path, sl, c), (sid, cids)) in comps.iter().zip(ids) {
        let n = notes.entry((*path).clone()).or_default();
        let drawn = match schlib::symbol_of(c, &sl.fonts, &mut n.rounding) {
            Ok(d) => d,
            Err(e) => {
                refused.push(refusal(path, &c.lib_ref, ObjKind::Symbol, &e));
                continue;
            }
        };
        n.display_modes += drawn.dropped.display_modes;
        for (k, v) in &drawn.dropped.graphics {
            *n.graphics.entry(k).or_default() += v;
        }
        n.ignored.extend(drawn.dropped.ignored.iter().cloned());
        if !drawn.dropped.sim.is_empty() {
            n.sim
                .push(format!("{} ({})", c.lib_ref, drawn.dropped.sim.join(", ")));
        }
        let sym = &drawn.symbol;
        let errors: Vec<Fault> = sym.check().into_iter().filter(Fault::is_error).collect();
        if let Some(first) = errors.first() {
            let e = first.error.clone().with("faults", fault::list(&errors));
            refused.push(refusal(path, &c.lib_ref, ObjKind::Symbol, &e));
            continue;
        }
        planned.push(Planned {
            kind: ObjKind::Symbol,
            text: doc::to_string::<symbol::Symbol>(sym, symbol::KIND, symbol::format_of(sym)),
            id: sid.clone(),
        });
        let mut uses = Vec::new();
        for (fname, pins) in &drawn.footprints {
            let id = match by_name.get(fname) {
                Some(Some(id)) => Some(id.clone()),
                Some(None) => None,
                None => {
                    let held: Vec<&Id> = lib
                        .footprints
                        .iter()
                        .filter(|(_, l)| l.item.as_ref().is_ok_and(|f| &f.name == fname))
                        .map(|(id, _)| id)
                        .collect();
                    (held.len() == 1).then(|| held[0].clone())
                }
            };
            match id {
                Some(id) => uses.push(Use {
                    footprint: LibRef::local(id),
                    pins: pins.clone(),
                }),
                None => {
                    n.unresolved.insert(fname.clone());
                }
            }
        }
        for cid in cids {
            let comp = crate::kicad::import::component(
                &drawn.props,
                LibRef::local(sid.clone()),
                uses.clone(),
            );
            planned.push(Planned {
                kind: ObjKind::Libcomp,
                text: doc::to_string(&comp, libcomp::KIND, libcomp::format_of(&comp)),
                id: cid,
            });
        }
    }

    let mut notices: Vec<Fault> = Vec::new();
    for (path, n) in &notes {
        notices.extend(n.faults(&shown(path)));
    }
    let plan = Plan {
        alias,
        planned,
        model_files,
        models_added,
        models_reused,
        models_found: Vec::new(),
        spice: None,
        notices,
        refused,
    };
    crate::libimport::finish(session, plan, opts.dry_run, &crate::libimport::Gate::Write)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::altium::pcblib::tests as pt;
    use crate::altium::schlib::text_record;

    /// A SchLib with `R` (a 10k resistor, pins 1 and 2, linked to
    /// `R0402`) and a PcbLib with `R0402`, in `dir`.
    fn libraries(dir: &Path) -> (PathBuf, PathBuf) {
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream(
            "FileHeader",
            &text_record(b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|CompCount=1|LibRef0=R|AliasCount0=1|Comp0Alias0=R_ALT"),
        );
        let data = [
            text_record(b"|RECORD=1|LibReference=R|ComponentDescription=Resistor|PartCount=2"),
            text_record(b"|RECORD=34|Text=R?|Name=Designator"),
            text_record(b"|RECORD=41|Name=Comment|Text=10k"),
            text_record(
                b"|RECORD=14|OwnerPartId=1|Location.X=-10|Location.Y=-4|Corner.X=10|Corner.Y=4",
            ),
            crate::altium::schlib::tests::pin_record(1, 4, 2, 10, -10, 0, "~", "1"),
            crate::altium::schlib::tests::pin_record(1, 4, 0, 10, 10, 0, "~", "2"),
            text_record(b"|RECORD=44"),
            text_record(b"|RECORD=45|ModelName=R0402|ModelType=PCBLIB|IsCurrent=T"),
        ]
        .concat();
        b.stream("R/Data", &data);
        let sch = dir.join("Passives.SchLib");
        std::fs::write(&sch, b.build()).unwrap();
        let prims = [
            pt::pad("1", 1, [-196_850, 0], [196_850, 196_850], 0, 2, true, None),
            pt::pad("2", 1, [196_850, 0], [196_850, 196_850], 0, 2, true, None),
        ]
        .concat();
        let pcb = dir.join("Passives.PcbLib");
        std::fs::write(
            &pcb,
            pt::library(&[("R0402", prims, "|PATTERN=R0402")], &[]),
        )
        .unwrap();
        (sch, pcb)
    }

    #[test]
    fn a_schlib_and_its_pcblib_import_and_import_again_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let (sch, pcb) = libraries(dir.path());
        let mut s = Session::open(&root).unwrap();
        let opts = Options {
            paths: vec![sch, pcb],
            ..Default::default()
        };
        let a = import(&mut s, &opts, None).unwrap();
        assert_eq!(a["refused"], serde_json::json!([]), "{a}");
        assert_eq!(
            a["symbols"]["added"],
            serde_json::json!(["lib/self/symbol/passives_r"])
        );
        assert_eq!(
            a["footprints"]["added"],
            serde_json::json!(["lib/self/footprint/passives_r0402"])
        );
        assert_eq!(
            a["components"]["added"],
            serde_json::json!([
                "lib/self/libcomp/passives_r",
                "lib/self/libcomp/passives_r_alt"
            ])
        );
        let c = std::fs::read_to_string(root.join("library/components/passives_r.json")).unwrap();
        assert!(c.contains("passives_r0402"), "{c}");
        assert!(c.contains("\"value\": \"10k\""), "{c}");
        let again = import(&mut s, &opts, None).unwrap();
        assert_eq!(again["files"], serde_json::json!([]));
    }

    /// A SchLib holding `LED 0603` and `LED_0603`, whose IDs collide;
    /// `LED 0603`'s two pins are both numbered 1 when `broken`.
    fn colliding(dir: &Path, broken: bool) -> PathBuf {
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream(
            "FileHeader",
            &text_record(b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|CompCount=2|LibRef0=LED 0603|LibRef1=LED_0603"),
        );
        for (name, second) in [
            ("LED 0603", if broken { "1" } else { "2" }),
            ("LED_0603", "2"),
        ] {
            let data = [
                text_record(format!("|RECORD=1|LibReference={name}|PartCount=2").as_bytes()),
                text_record(b"|RECORD=34|Text=D?|Name=Designator"),
                crate::altium::schlib::tests::pin_record(1, 4, 2, 10, -10, 0, "A", "1"),
                crate::altium::schlib::tests::pin_record(1, 4, 0, 10, 10, 0, "K", second),
                text_record(b"|RECORD=44"),
            ]
            .concat();
            b.stream(&format!("{name}/Data"), &data);
        }
        let sch = dir.join("Leds.SchLib");
        std::fs::write(&sch, b.build()).unwrap();
        sch
    }

    #[test]
    fn a_refused_component_keeps_its_ids_so_a_sibling_never_moves() {
        let run = |broken: bool| {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("p");
            crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
            let sch = colliding(dir.path(), broken);
            let mut s = Session::open(&root).unwrap();
            let opts = Options {
                paths: vec![sch],
                ..Default::default()
            };
            import(&mut s, &opts, None).unwrap()
        };
        let broken = run(true);
        let fixed = run(false);
        assert_eq!(broken["refused"].as_array().unwrap().len(), 1, "{broken}");
        assert_eq!(fixed["refused"], serde_json::json!([]), "{fixed}");
        assert_eq!(
            broken["symbols"]["added"],
            serde_json::json!(["lib/self/symbol/leds_led_0603-2"])
        );
        assert_eq!(
            fixed["symbols"]["added"],
            serde_json::json!([
                "lib/self/symbol/leds_led_0603",
                "lib/self/symbol/leds_led_0603-2"
            ])
        );
        assert_eq!(
            broken["components"]["added"],
            serde_json::json!(["lib/self/libcomp/leds_led_0603-2"])
        );
    }

    #[test]
    fn only_altium_libraries_are_taken() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let mut s = Session::open(&root).unwrap();
        let other = dir.path().join("x.kicad_sym");
        std::fs::write(&other, "").unwrap();
        let e = import(
            &mut s,
            &Options {
                paths: vec![other],
                ..Default::default()
            },
            None,
        )
        .err()
        .unwrap();
        assert_eq!(e.code, Code::InvalidParam);
        let bad = dir.path().join("bad.SchLib");
        std::fs::write(&bad, b"not a compound file at all").unwrap();
        let e = import(
            &mut s,
            &Options {
                paths: vec![bad],
                ..Default::default()
            },
            None,
        )
        .err()
        .unwrap();
        assert_eq!(e.code, Code::ImportUnreadable);
        assert_eq!(e.details["reason"], "not_compound");
    }
}
