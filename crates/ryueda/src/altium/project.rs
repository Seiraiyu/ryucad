//! An Altium project, schematic or board read into the import model
//! (design 1145 phase 6, ryueda 11.D): the `.PrjPcb`'s documents read in
//! parallel, the sheets joined (`design`), the library drawn from the
//! placed parts (`parts`) and footprints from the board or the project's
//! `.PcbLib`s.

use super::design::{self, SheetFile};
use super::parts::{self, Device, SheetIn};
use super::prjpcb::{self, Project, Scope};
use super::units::Rounding;
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::import::model::{Import, Key, LibFootprint, Note, SourceKind};
use ryu_session::job::{Job, Phase};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A project of one sheet: what `import design x.SchDoc` reads.
fn lone(sheet: &str) -> Project {
    Project {
        scope: Scope::Automatic,
        power_names_win: false,
        port_names: false,
        entry_names: true,
        sheet_numbers: false,
        channel_format: "$Component_$RoomName".into(),
        channel_separator: "_".into(),
        parameters: BTreeMap::new(),
        sheets: vec![sheet.to_owned()],
        boards: Vec::new(),
        libraries: Vec::new(),
    }
}

fn read_bytes(p: &Path) -> Result<Vec<u8>> {
    std::fs::read(p).map_err(|e| Error::io(p, &e))
}

/// A file's notes: its lengths rounded, its text's code page assumed.
pub fn file_notes(source: &str, r: Rounding, assumed: usize) -> Vec<Note> {
    let mut out = Vec::new();
    if r.count > 0 {
        out.push(Note(
            Fault::warning(
                Code::ImportRounded,
                format!(
                    "{source}: {} lengths rounded to a whole nanometre, the largest by {} pm",
                    r.count, r.largest_pm
                ),
            )
            .with("source", source)
            .with("item", "lengths")
            .with("count", r.count)
            .with("largest_pm", r.largest_pm),
        ));
    }
    if assumed > 0 {
        out.push(Note(
            Fault::warning(
                Code::ImportCodepageAssumed,
                format!(
                    "{source}: {assumed} values outside ASCII read as Windows-1252; the file names no code page"
                ),
            )
            .with("source", source)
            .with("item", "text")
            .with("count", assumed),
        ));
    }
    out
}

/// A document's key: its path from the project's folder, `/` between.
fn key_of(doc: &str) -> String {
    doc.replace('\\', "/").trim_start_matches("./").to_owned()
}

/// The project's libraries' footprints, by `<library> <name>`.
fn library_footprints(
    folder: &Path,
    project: &Project,
    list: &mut Vec<PathBuf>,
    notes: &mut Vec<Note>,
) -> Result<BTreeMap<String, LibFootprint>> {
    let mut out = BTreeMap::new();
    for l in &project.libraries {
        if !l.to_ascii_lowercase().ends_with(".pcblib") {
            continue;
        }
        let Ok(path) = prjpcb::resolve(folder, l) else {
            notes.push(Note::warning(
                Code::ImportIgnored,
                &key_of(l),
                "library",
                "a project library that isn't there: its footprints are looked for on the board only",
            ));
            continue;
        };
        let bytes = read_bytes(&path)?;
        let lib = super::pcblib::read(&bytes).map_err(|b| b.error(&path))?;
        list.push(path.clone());
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut r = Rounding::default();
        let mut noted = super::pcblib::Noted::default();
        for raw in &lib.footprints {
            match super::pcblib::to_footprint(raw, &BTreeMap::new(), &mut r, &mut noted) {
                Ok((f, _)) => {
                    out.insert(
                        format!("{stem} {}", raw.name),
                        LibFootprint {
                            footprint: f,
                            models: Vec::new(),
                        },
                    );
                }
                Err(e) => notes.push(Note(
                    Fault::warning(e.code, e.message.clone())
                        .with("source", key_of(l))
                        .with("item", &raw.name),
                )),
            }
        }
        notes.extend(file_notes(&key_of(l), r, lib.text.assumed));
    }
    Ok(out)
}

/// An Altium project, schematic or board into the import model, and
/// every file read (for the record's hashes).
pub fn read(path: &Path, job: &Job) -> Result<(Import, Vec<PathBuf>)> {
    job.check()?;
    let folder = path.parent().map(PathBuf::from).unwrap_or_default();
    let ext = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("altium")
        .to_owned();
    let mut list = vec![path.to_path_buf()];
    let project = match ext.as_str() {
        "prjpcb" => prjpcb::read(path, &read_bytes(path)?)?,
        "schdoc" => lone(&path.file_name().unwrap_or_default().to_string_lossy()),
        _ => {
            return Err(Error::new(
                Code::ImportUnsupported,
                format!("{}: a board alone isn't read yet", path.display()),
            )
            .with("path", path)
            .with("reason", "board_only"));
        }
    };
    let mut m = Import::new(SourceKind::Altium);
    let stage = job.begin(
        Phase::Import,
        "files",
        project.sheets.len() + project.boards.len(),
    );
    // Sheets, read in parallel, taken in the project's order.
    let read_sheet = |doc: &String| -> Result<(PathBuf, SheetFile)> {
        stage.step(|| doc.clone())?;
        let p = if ext == "schdoc" {
            path.to_path_buf()
        } else {
            prjpcb::resolve(&folder, doc)?
        };
        let bytes = read_bytes(&p)?;
        let d = super::sch::read(&bytes).map_err(|b| b.error(&p))?;
        let parts = super::sch::parts(&d);
        Ok((
            p,
            SheetFile {
                key: key_of(doc),
                doc: d,
                parts,
            },
        ))
    };
    let read: Vec<Result<(PathBuf, SheetFile)>> = {
        use rayon::prelude::*;
        project.sheets.par_iter().map(read_sheet).collect()
    };
    let mut sheets = Vec::new();
    for r in read {
        let (p, s) = r?;
        list.push(p);
        sheets.push(s);
    }
    job.check()?;
    let mut notes: Vec<Note> = Vec::new();
    let joined = design::join(&stem, &project, &sheets, &mut notes)?;
    // The library.
    let ins: Vec<SheetIn> = sheets
        .iter()
        .map(|s| SheetIn {
            name: &s.key,
            doc: &s.doc,
            parts: &s.parts,
        })
        .collect();
    let mut rounding: BTreeMap<String, Rounding> = BTreeMap::new();
    let mut r = Rounding::default();
    let (symbols, devices) = parts::devices(&ins, &mut notes, &mut r)?;
    if r.count > 0 {
        rounding.insert(sheets[0].key.clone(), r);
    }
    let footprints = library_footprints(&folder, &project, &mut list, &mut notes)?;
    let footprint_of = |d: &Device| -> Option<String> {
        d.drawn.footprints.iter().find_map(|(name, _)| {
            footprints
                .keys()
                .find(|k| k.rsplit_once(' ').is_some_and(|(_, n)| n == name))
                .cloned()
        })
    };
    let (components, per) = parts::components(&devices, footprint_of);
    for d in &devices {
        if d.drawn.dropped.sim > 0 {
            notes.push(
                Note::warning(
                    Code::ImportSimModelDropped,
                    "library",
                    &d.symbol,
                    "a simulation model: ryueda holds no simulation data yet",
                )
                .with("field", "SIM")
                .with("reason", "no_binding"),
            );
        }
        if footprint_of(d).is_none()
            && let Some((name, _)) = d.drawn.footprints.first()
        {
            notes.push(
                Note::warning(
                    Code::ImportFootprintMissing,
                    "library",
                    &d.symbol,
                    "its footprint isn't in the project: no board or library holds it",
                )
                .with("footprint", name),
            );
        }
    }
    // Each design component's library component, from its device.
    let mut device_of: BTreeMap<Key, usize> = BTreeMap::new();
    for (di, d) in devices.iter().enumerate() {
        for &(s, p) in &d.members {
            let key = &sheets[s].key;
            let uid = &joined.translated[key].uids[p];
            device_of.insert(Key::new("component", format!("{key}:{uid}")), di);
        }
    }
    let mut design = joined.built.design;
    for b in design.blocks.values_mut() {
        for (ck, c) in b.components.iter_mut() {
            let Some(&di) = device_of.get(ck) else {
                continue;
            };
            let (of, params) = &per[di];
            c.of = of.clone();
            c.parameters = params.clone();
            c.footprint = components
                .get(of)
                .and_then(|s| s.footprints.first().cloned());
            let v = components
                .get(of)
                .map(|s| s.fields.value.clone())
                .unwrap_or_default();
            c.value = (!v.is_empty()).then_some(v);
        }
    }
    m.library.symbols = symbols;
    m.library.components = components;
    m.library.footprints = footprints;
    for s in &sheets {
        m.notes.extend(file_notes(
            &s.key,
            rounding.remove(&s.key).unwrap_or_default(),
            s.doc.text.assumed,
        ));
    }
    m.notes.extend(notes);
    m.design = Some(design);
    list.sort();
    list.dedup();
    Ok((m, list))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::altium::sch::tests::schdoc;
    use crate::import::model::To;

    /// A project in `dir`: `p.PrjPcb` and `sch/top.SchDoc` with `R1`
    /// between power ports `+5V` and `GND`.
    pub fn small(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir.join("sch")).unwrap();
        std::fs::write(
            dir.join("sch/top.SchDoc"),
            schdoc(
                &[
                    "|RECORD=31",
                    "|RECORD=1|LibReference=R|SourceLibraryName=Passives.SchLib|UniqueID=RU|PartCount=2|CurrentPartId=1|Location.X=100",
                    "|RECORD=2|OwnerIndex=1|Location.X=110|Location.Y=0|PinLength=10|PinConglomerate=2|Designator=1|Electrical=4",
                    "|RECORD=2|OwnerIndex=1|Location.X=110|Location.Y=0|PinLength=10|PinConglomerate=0|Designator=2|Electrical=4",
                    "|RECORD=34|OwnerIndex=1|Text=R1",
                    "|RECORD=41|OwnerIndex=1|Name=Value|Text=10k",
                    "|RECORD=17|Location.X=100|Location.Y=0|Text=+5V",
                    "|RECORD=17|Location.X=120|Location.Y=0|Text=GND",
                ],
                None,
            ),
        )
        .unwrap();
        let p = dir.join("p.PrjPcb");
        std::fs::write(
            &p,
            "[Design]\r\nHierarchyMode=0\r\n\r\n[Document1]\r\nDocumentPath=sch\\top.SchDoc\r\n",
        )
        .unwrap();
        p
    }

    #[test]
    fn a_project_of_one_sheet_reads_into_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let p = small(dir.path());
        let (m, files) = read(&p, &Job::default()).unwrap();
        assert_eq!(m.kind, SourceKind::Altium);
        assert_eq!(files.len(), 2);
        let d = m.design.as_ref().unwrap();
        assert_eq!(d.blocks.len(), 1);
        let b = &d.blocks[&d.root];
        assert_eq!(b.components.len(), 1);
        let c = b.components.values().next().unwrap();
        assert_eq!(c.refdes, "R1");
        assert_eq!(c.pins["1"], To::Rail("+5V".into()));
        assert_eq!(c.pins["2"], To::Rail("GND".into()));
        assert_eq!(c.of, "Passives R 10k");
        assert_eq!(c.value.as_deref(), Some("10k"));
        assert_eq!(m.library.symbols.keys().collect::<Vec<_>>(), ["Passives R"]);
        assert!(m.library.components.contains_key("Passives R 10k"));
    }

    #[test]
    fn a_project_imports_through_import_design() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let p = small(&src);
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let mut s = crate::session::Session::open(&root).unwrap();
        let ask = crate::import::request::Ask {
            path: p,
            ..Default::default()
        };
        let a = crate::import::request::design(&mut s, &ask, None, &Job::default()).unwrap();
        assert_eq!(a["faults"], serde_json::json!([]), "{a}");
        assert_eq!(a["source"], "altium");
        let written = a["written"].to_string();
        assert!(written.contains("designs/"), "{a}");
        assert!(written.contains("library/symbols/passives_r.json"), "{a}");
        assert!(
            written.contains("library/components/passives_r_10k.json"),
            "{a}"
        );
    }
}
