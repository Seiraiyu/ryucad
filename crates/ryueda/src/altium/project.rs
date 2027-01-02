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
        harness_files: Vec::new(),
        harnesses: Default::default(),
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
    let mut project = match ext.as_str() {
        "prjpcb" => prjpcb::read(path, &read_bytes(path)?)?,
        "schdoc" => {
            // A sheet alone, and the sheets its sheet symbols place, found
            // beside it.
            let mut p = lone(&path.file_name().unwrap_or_default().to_string_lossy());
            let mut i = 0;
            while i < p.sheets.len() && i < 1_000 {
                let doc = prjpcb::resolve(&folder, &p.sheets[i])?;
                let d = super::sch::read(&read_bytes(&doc)?).map_err(|b| b.error(&doc))?;
                for r in d.recs.iter().filter(|r| r.kind == 33) {
                    if let Some(f) = r.props.get("Text").map(str::trim).filter(|f| !f.is_empty())
                        && !p.sheets.iter().any(|x| x.eq_ignore_ascii_case(f))
                        && prjpcb::resolve(&folder, f).is_ok()
                    {
                        p.sheets.push(f.to_owned());
                    }
                }
                i += 1;
            }
            p
        }
        _ => {
            // A board alone (design 1145's board-only import).
            let mut p = lone("");
            p.sheets.clear();
            p.boards = vec![
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            ];
            p
        }
    };
    // Harness definition files (plan 18.C): their types, by name; one
    // missing or with lines unread is a warning, never a refusal.
    let mut harness_notes: Vec<Note> = Vec::new();
    for doc in project.harness_files.clone() {
        let read = prjpcb::resolve(&folder, &doc).and_then(|p| Ok((read_bytes(&p)?, p)));
        let (bytes, p) = match read {
            Ok(x) => x,
            Err(e) => {
                harness_notes.push(Note::warning(
                    Code::ImportIgnored,
                    &doc,
                    "harness",
                    &format!("{doc}'s harness types aren't read: {}", e.message),
                ));
                continue;
            }
        };
        let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes));
        let (defs, bad) = super::harness_file::read(&text);
        if !bad.is_empty() {
            harness_notes.push(
                Note::warning(
                    Code::ImportIgnored,
                    &doc,
                    "harness",
                    &format!("{doc}: lines {bad:?} aren't NAME=MEMBER,MEMBER: skipped"),
                )
                .with("lines", bad),
            );
        }
        for d in defs {
            project.harnesses.insert(d.name.to_uppercase(), d);
        }
        list.push(p);
    }
    let mut m = Import::new(SourceKind::Altium);
    let stage = job.begin(
        Phase::Import,
        "files",
        project.sheets.len() + project.boards.len(),
    );
    // Sheets, read in parallel, taken in the project's order.
    let read_sheet = |doc: &String| -> Result<(PathBuf, SheetFile)> {
        stage.step(|| doc.clone())?;
        let p = prjpcb::resolve(&folder, doc)?;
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
    let mut notes: Vec<Note> = harness_notes;
    let joined = if sheets.is_empty() {
        // No schematic: a design of the board's own, its root empty.
        let root = Key::new("block", "/");
        design::Joined {
            files: crate::kicad::hier::Files {
                name: stem.clone(),
                root: String::new(),
                sheets: BTreeMap::new(),
                symbols: BTreeMap::new(),
            },
            built: crate::kicad::hier::Built {
                design: crate::import::model::Design {
                    name: stem.clone(),
                    root: root.clone(),
                    blocks: [(
                        root,
                        crate::import::model::Block {
                            name: stem.clone(),
                            ..Default::default()
                        },
                    )]
                    .into(),
                    rails: Default::default(),
                    classes: Default::default(),
                    harnesses: Default::default(),
                },
                comps: BTreeMap::new(),
                notes: Vec::new(),
                placed: BTreeMap::new(),
            },
            join: super::connect::Join::Global,
            scope: crate::import::record::NetScope {
                mode: "automatic".into(),
                resolved: "global".into(),
                because: "no schematic".into(),
            },
            translated: BTreeMap::new(),
        }
    } else {
        design::join(&stem, &project, &sheets, &mut notes)?
    };
    let mut design = joined.built.design.clone();
    m.scope = (!sheets.is_empty()).then(|| joined.scope.clone());
    // The board.
    let mut board_fps: BTreeMap<String, LibFootprint> = BTreeMap::new();
    let mut board_fp_of: BTreeMap<Key, String> = BTreeMap::new();
    let mut generated = crate::import::model::Library::default();
    let board = match project.boards.as_slice() {
        [] => None,
        [one] => Some(one.clone()),
        many => {
            // Several boards (a board and its panel): the one named as
            // the project is, the others said.
            let named: Vec<&String> = many
                .iter()
                .filter(|d| {
                    let f = d.rsplit(['\\', '/']).next().unwrap_or(d);
                    f.rsplit_once('.')
                        .is_some_and(|(s, _)| s.eq_ignore_ascii_case(&stem))
                })
                .collect();
            let [one] = named.as_slice() else {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "{} names {} boards ({}) and none is named as the project: ryueda imports one",
                        path.display(),
                        many.len(),
                        many.join(", ")
                    ),
                )
                .with("param", "path"));
            };
            for d in many.iter().filter(|d| d != one) {
                notes.push(
                    Note::warning(
                        Code::ImportIgnored,
                        &key_of(d),
                        "board",
                        &format!(
                            "a second board of the project: {} is the one imported",
                            key_of(one)
                        ),
                    )
                    .with("field", "board.other"),
                );
            }
            Some((*one).clone())
        }
    };
    if let Some(doc) = board {
        stage.step(|| doc.clone())?;
        let bp = prjpcb::resolve(&folder, &doc)?;
        let source = key_of(&doc);
        let mut pcb = super::pcb::read(&read_bytes(&bp)?).map_err(|b| b.error(&bp))?;
        pcb.parameters = project
            .parameters
            .iter()
            .map(|(k, v)| (k.to_lowercase(), v.clone()))
            .collect();
        list.push(bp);
        let sch = super::board::Sch {
            files: &joined.files,
            placed: &joined.built.placed,
        };
        let mut r = Rounding::default();
        let mut bnotes = Vec::new();
        let mapped = super::board::map(
            &pcb,
            &source,
            &sch,
            &mut design,
            &BTreeMap::new(),
            &mut bnotes,
            &mut r,
        )?;
        notes.extend(bnotes);
        notes.extend(file_notes(&source, r, pcb.text.assumed));
        let mut skipped: Vec<String> = Vec::new();
        for (k, (mut f, bodies)) in mapped.footprints {
            let mut models = Vec::new();
            for b in bodies.iter().filter(|b| !b.model_id.is_empty()) {
                match super::board::model_of(&pcb, &b.model_id, &source) {
                    None => skipped.push(b.model_id.clone()),
                    Some(r) => {
                        let (bytes, name) = r?;
                        f.models.push(crate::footprint::Placed {
                            model: crate::footprint::Model::Step(crate::footprint::StepModel {
                                path: String::new(),
                                blake3: String::new(),
                            }),
                            offset_nm: b.offset_nm,
                            rotation_mdeg: b.rotation_mdeg,
                            scale_ppm: [1_000_000; 3],
                        });
                        models.push((std::sync::Arc::from(bytes), name));
                    }
                }
            }
            board_fps.insert(
                k,
                LibFootprint {
                    footprint: f,
                    models,
                },
            );
        }
        if !skipped.is_empty() {
            skipped.sort();
            skipped.dedup();
            notes.push(
                Note::warning(
                    Code::ImportModelSkipped,
                    &source,
                    "models",
                    &format!(
                        "{} bodies name models the board doesn't embed",
                        skipped.len()
                    ),
                )
                .with("count", skipped.len()),
            );
        }
        board_fp_of = mapped.footprint_of;
        generated = mapped.generated;
        m.boards.insert(Key::new("board", &source), mapped.board);
    }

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
    let (mut symbols, mut devices) = parts::devices(&ins, &mut notes, &mut r)?;
    if r.count > 0 {
        rounding.insert(sheets[0].key.clone(), r);
    }
    let mut footprints = library_footprints(&folder, &project, &mut list, &mut notes)?;
    // Each device's component, for the footprint its part has on the
    // board.
    let mut ck_of_device: BTreeMap<usize, Vec<Key>> = BTreeMap::new();
    for (di, d) in devices.iter().enumerate() {
        for &(s, p) in &d.members {
            let key = &sheets[s].key;
            let uid = &joined.translated[key].uids[p];
            ck_of_device
                .entry(di)
                .or_default()
                .push(Key::new("component", format!("{key}:{uid}")));
        }
    }
    // Each device's footprint: its part's on the board, else a project
    // library's of the name its implementation gives.
    let fk_of: Vec<Option<String>> = devices
        .iter()
        .enumerate()
        .map(|(di, d)| {
            ck_of_device
                .get(&di)
                .into_iter()
                .flatten()
                .find_map(|ck| board_fp_of.get(ck).cloned())
                .or_else(|| {
                    d.drawn.footprints.iter().find_map(|(name, _)| {
                        footprints
                            .keys()
                            .find(|k| k.rsplit_once(' ').is_some_and(|(_, n)| n == name))
                            .cloned()
                    })
                })
        })
        .collect();
    // A device whose footprint lacks a pad for one of its pins (a pad the
    // designer deleted on the board: Altium leaves the pin unconnected)
    // takes a variant of its symbol with those pins not connected.
    let pads_of = |k: &str| -> Option<std::collections::BTreeSet<String>> {
        let f = board_fps.get(k).or_else(|| footprints.get(k))?;
        Some(
            f.footprint
                .pads
                .values()
                .filter_map(|p| p.number.clone())
                .collect(),
        )
    };
    let mut variants: Vec<(usize, String, crate::symbol::Symbol, Vec<String>)> = Vec::new();
    for (di, d) in devices.iter().enumerate() {
        let (Some(fk), Some(sym)) = (fk_of[di].clone(), symbols.get(&d.symbol)) else {
            continue;
        };
        let Some(pads) = pads_of(&fk) else { continue };
        let missing: Vec<String> = sym
            .pins
            .iter()
            .filter(|(n, p)| !pads.contains(*n) && p.ty != crate::symbol::PinType::NoConnect)
            .map(|(n, _)| n.clone())
            .collect();
        if missing.is_empty() {
            continue;
        }
        let mut v = sym.clone();
        for n in &missing {
            if let Some(p) = v.pins.get_mut(n) {
                p.ty = crate::symbol::PinType::NoConnect;
            }
        }
        variants.push((
            di,
            format!("{} nc {}", d.symbol, missing.join(" ")),
            v,
            missing,
        ));
    }
    for (di, key, v, missing) in variants {
        notes.push(
            Note::warning(
                Code::ImportSymbolDiffers,
                "library",
                &devices[di].designator,
                &format!(
                    "pins {} have no pad on the board's footprint: a symbol with them not connected",
                    missing.join(", ")
                ),
            )
            .with("kind", "symbol")
            .with("symbol", &key),
        );
        symbols.entry(key.clone()).or_insert(v);
        devices[di].symbol = key;
    }
    let footprint_of = |d: &Device| -> Option<String> {
        let di = devices.iter().position(|x| std::ptr::eq(x, d))?;
        fk_of[di].clone()
    };
    let (components, per) = parts::components(&devices, footprint_of);
    for d in &devices {
        if !d.drawn.dropped.sim.is_empty() {
            let models = d.drawn.dropped.sim.join(", ");
            notes.push(
                Note::warning(
                    Code::ImportSimModelDropped,
                    "library",
                    &d.symbol,
                    &format!(
                        "simulation model {models} isn't imported: Altium keeps it in a model file the project doesn't list"
                    ),
                )
                .with("field", "SIM")
                .with("model", &models)
                .with("reason", "no_model_file"),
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
    m.library.symbols.append(&mut generated.symbols);
    m.library.components.append(&mut generated.components);
    footprints.append(&mut board_fps);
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
                    "|RECORD=41|Name=PCBNumber|Text=the sheet's",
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

    /// `small`'s project with a board placing R1 at (1000, 500) mil,
    /// turned 90°, on the bottom, its designator text `des`.
    pub fn with_board(dir: &Path, des: &str, uid: &str) -> PathBuf {
        use crate::altium::pcb::tests::{board6, via};
        with_board_vias(
            dir,
            des,
            uid,
            &board6(2000, 1000),
            &via(1, [500_000, 500_000], 240_000, 120_000, [1, 32]),
        )
    }

    /// [`with_board`] with its board's `Board6` record and its vias given
    /// (ryueda 22.B).
    pub fn with_board_vias(dir: &Path, des: &str, uid: &str, board: &str, vias: &[u8]) -> PathBuf {
        with_board_texts(dir, des, uid, board, vias, &[])
    }

    /// [`with_board_vias`] with texts of the caller's.
    fn with_board_texts(
        dir: &Path,
        des: &str,
        uid: &str,
        board: &str,
        vias: &[u8],
        texts: &[u8],
    ) -> PathBuf {
        use crate::altium::pcb::tests::{props_data, text, track};
        let p = small(dir);
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream("Board6/Data", &props_data(&[board]));
        b.stream("Nets6/Data", &props_data(&["|NAME=+5V", "|NAME=GND"]));
        b.stream(
            "Components6/Data",
            &props_data(&[&format!(
                "|PATTERN=R0402|SOURCEDESIGNATOR=R1|SOURCEUNIQUEID={uid}|X=1000mil|Y=500mil|ROTATION= 9.00000000000000E+0001|LAYER=BOTTOM"
            )]),
        );
        let mut all = text(34, 0, [0, 0], des, true);
        all.extend(texts);
        b.stream("Texts6/Data", &all);
        let mut tracks = track(1, 0, [0, 0], [1_000_000, 0], 100_000);
        tracks.extend(track(1, 0xFFFF, [0, 0], [0, 1_000_000], 100_000));
        tracks.extend(track(1, 0, [0, 0], [1_000_000, 0], 100_000));
        b.stream("Tracks6/Data", &tracks);
        b.stream("Vias6/Data", vias);
        let square = "|KIND0=0|VX0=0mil|VY0=0mil|KIND1=0|VX1=500mil|VY1=0mil|KIND2=0|VX2=500mil|VY2=500mil|KIND3=0|VX3=0mil|VY3=500mil";
        b.stream(
            "Polygons6/Data",
            &props_data(&[
                &format!("|LAYER=TOP|NET=1|POLYGONTYPE=Polygon|HATCHSTYLE=Solid|POURINDEX=46|REMOVEDEAD=FALSE|MINPRIMLENGTH=3mil|UNIQUEID=PA{square}"),
                &format!("|LAYER=TOP|NET=0|POLYGONTYPE=Polygon|HATCHSTYLE=Solid|POURINDEX=45|REMOVENECKS=TRUE|NECKWIDTHTHRESHOLD=5mil|MINPRIMLENGTH=3mil|UNIQUEID=PB{square}"),
                &format!("|LAYER=TOPSOLDER|NET=1|POLYGONTYPE=Polygon|UNIQUEID=PC{square}"),
            ]),
        );
        std::fs::create_dir_all(dir.join("PCB")).unwrap();
        std::fs::write(dir.join("PCB/b.PcbDoc"), b.build()).unwrap();
        let mut t = std::fs::read_to_string(&p).unwrap();
        t.push_str("\r\n[Document2]\r\nDocumentPath=PCB\\b.PcbDoc\r\n");
        std::fs::write(&p, t).unwrap();
        p
    }

    /// A four-layer board's via of stack mode 2: a smaller pad on Altium's
    /// first mid layer (the board's in1) and its pad on the second
    /// removed as unused (ryueda 22.B, #1402).
    #[test]
    fn a_stacked_via_keeps_its_inner_diameters_and_removed_pads() {
        use crate::altium::pcb::tests::{board6, via_stacked};
        use crate::board::file::CopperLayer;
        let dir = tempfile::tempdir().unwrap();
        let four = board6(2000, 1000)
            .replace("|LAYER1NEXT=32", "|LAYER1NEXT=2|LAYER2NEXT=3|LAYER3NEXT=32");
        let mut ds = [240_000; 32];
        ds[1] = 180_000;
        let mut removed = [false; 32];
        removed[2] = true;
        let p = with_board_vias(
            dir.path(),
            "R7",
            "\\RU",
            &four,
            &via_stacked(
                1,
                [500_000, 500_000],
                240_000,
                120_000,
                [1, 32],
                2,
                ds,
                removed,
            ),
        );
        let (m, _) = read(&p, &Job::default()).unwrap();
        let b = &m.boards[&Key::new("board", "PCB/b.PcbDoc")];
        let (_, v) = b.vias.values().next().unwrap();
        assert_eq!(v.diameter_nm, 609_600);
        assert_eq!(v.layers, BTreeMap::from([(CopperLayer::Inner(1), 457_200)]));
        assert_eq!(v.unused, crate::footprint::Unused::RemoveKeepEnds);
    }

    /// A four-layer board with a via from top to in1 has a preset that
    /// offers blind vias, said once; one of through vias keeps its
    /// preset's (#2394).
    #[test]
    fn a_board_with_blind_vias_has_a_preset_that_offers_them() {
        use crate::altium::pcb::tests::{board6, via};
        let four = board6(2000, 1000)
            .replace("|LAYER1NEXT=32", "|LAYER1NEXT=2|LAYER2NEXT=3|LAYER3NEXT=32");
        for (span, blind) in [([1, 2], true), ([1, 32], false)] {
            let dir = tempfile::tempdir().unwrap();
            let v = via(1, [500_000, 500_000], 240_000, 120_000, span);
            let p = with_board_vias(dir.path(), "R7", "\\RU", &four, &v);
            let (m, _) = read(&p, &Job::default()).unwrap();
            let b = &m.boards[&Key::new("board", "PCB/b.PcbDoc")];
            assert_eq!(b.vias.len(), 1);
            assert_eq!(b.preset.blind_vias, blind, "{span:?}");
            let said: Vec<_> = m
                .notes
                .iter()
                .filter(|n| n.0.error.code == Code::ImportBlindVias)
                .map(|n| n.0.error.details["count"].clone())
                .collect();
            assert_eq!(said, vec![serde_json::json!(1); usize::from(blind)]);
        }
    }

    #[test]
    fn a_board_places_its_components_by_their_schematic_parts() {
        let dir = tempfile::tempdir().unwrap();
        let p = with_board(dir.path(), "R7", "\\RU");
        let (m, files) = read(&p, &Job::default()).unwrap();
        assert_eq!(files.len(), 3);
        let b = &m.boards[&Key::new("board", "PCB/b.PcbDoc")];
        assert_eq!(b.outline.edges.len(), 4);
        let (occ, pl) = b.placements.iter().next().unwrap();
        assert_eq!(occ.len(), 1);
        assert_eq!(pl.at, [25_400_000, 12_700_000]);
        // Altium's 90° on the bottom: ryueda's mirror is about the other
        // axis, so 270° (`board::placement`).
        assert_eq!(pl.rotation_mdeg, 270_000);
        assert_eq!(pl.side, crate::board::file::PlacementSide::Bottom);
        let d = m.design.as_ref().unwrap();
        let c = &d.blocks[&d.root].components[&occ[0]];
        assert_eq!(c.refdes, "R7", "the board's designator");
        // Tracks on the rails' nets, by their contents; a twin left out and
        // said, one of no net a copper drawing (#2175).
        use crate::import::model::NetRef;
        assert_eq!(b.tracks.len(), 1);
        let (nr, t) = b.tracks.values().next().unwrap();
        assert_eq!(*nr, NetRef::Rail("+5V".into()));
        assert_eq!(t.points, [[0, 0], [2_540_000, 0]]);
        let (vr, v) = b.vias.values().next().unwrap();
        assert_eq!(*vr, NetRef::Rail("GND".into()));
        assert_eq!(
            (v.drill_nm, v.diameter_nm, v.from),
            (304_800, 609_600, None)
        );
        let reasons: Vec<&serde_json::Value> = m
            .notes
            .iter()
            .filter(|n| n.0.error.details["item"] == "tracks")
            .map(|n| &n.0.error.details["reason"])
            .collect();
        assert_eq!(reasons, ["duplicate"]);
        let copper: Vec<_> = b
            .drawings
            .values()
            .filter(|d| d.layer == "copper.top")
            .collect();
        assert_eq!(copper.len(), 1);
        assert_eq!(
            copper[0].shape,
            crate::footprint::Shape::Line {
                start: [0, 0],
                end: [0, 2_540_000],
                width_nm: 254_000,
            }
        );
        // Pours: the lower POURINDEX pours first (higher), whatever its
        // size (gbpp's run 42 to 47: ryueda 11.F, round gate-altium-1), the
        // mask's left out.
        let pa = &b.pours[&Key::new("pour", "PA")];
        let pb = &b.pours[&Key::new("pour", "PB")];
        assert_eq!(pa.0, NetRef::Rail("GND".into()));
        assert!(pb.1.priority > pa.1.priority);
        assert_eq!(pa.1.islands, crate::board::pour::Islands::Keep);
        assert_eq!(pa.1.min_width_nm, Some(76_200));
        // Necks removed under their threshold (gbpp, #1549): the larger.
        assert_eq!(pb.1.min_width_nm, Some(127_000));
        assert_eq!(pa.1.contour.as_ref().unwrap().edges.len(), 4);
        assert_eq!(b.pours.len(), 2);
        assert!(
            m.notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "mask_polygon")
        );
        let dir = tempfile::tempdir().unwrap();
        let p = with_board(dir.path(), "R1", "\\NOPE");
        let (m, _) = read(&p, &Job::default()).unwrap();
        assert_eq!(
            m.boards.values().next().unwrap().placements.len(),
            1,
            "a part of its own"
        );
        assert!(
            m.notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "generated_symbol")
        );
    }

    /// #2330: a board's special string reads the project's parameter, not
    /// one of the same name on a sheet (`small`'s): Altium's boards hold no
    /// parameters and a sheet's don't reach them.
    #[test]
    fn a_boards_special_string_reads_the_project_over_a_sheet() {
        use crate::altium::pcb::tests::{board6, text, via};
        let read_with = |parameter: &str| {
            let dir = tempfile::tempdir().unwrap();
            let p = with_board_texts(
                dir.path(),
                "R1",
                "\\RU",
                &board6(2000, 1000),
                &via(1, [500_000, 500_000], 240_000, 120_000, [1, 32]),
                &text(1, 0xFFFF, [6_000_000, 6_000_000], ".PCBNumber", false),
            );
            let mut t = std::fs::read_to_string(&p).unwrap();
            t.push_str(parameter);
            std::fs::write(&p, t).unwrap();
            let (m, _) = read(&p, &Job::default()).unwrap();
            let texts: Vec<String> = m
                .boards
                .values()
                .flat_map(|b| b.drawings.values())
                .filter_map(|g| match &g.shape {
                    crate::footprint::Shape::Text { text, .. } if g.layer == "copper.top" => {
                        Some(text.clone())
                    }
                    _ => None,
                })
                .collect();
            let said = |reason: &str| {
                let mut of = m.notes.iter().map(|n| &n.0.error.details);
                of.any(|d| d["reason"] == reason)
            };
            (texts, said("special_string_value"), said("special_string"))
        };
        assert_eq!(
            read_with("\r\n[Parameter1]\r\nName=PCBNumber\r\nValue=P-2\r\n"),
            (vec!["P-2".to_owned()], true, false)
        );
        // The sheet's alone is no value of the board's.
        assert_eq!(read_with(""), (vec![".PCBNumber".to_owned()], false, true));
    }

    /// `with_board`'s board with an embedded model on R1's body, its
    /// checksum as written or `bad`.
    fn with_model(dir: &Path, bad: bool) -> PathBuf {
        use crate::altium::pcb::tests::props_data;
        let p = with_board(dir, "R1", "\\RU");
        let bp = dir.join("PCB/b.PcbDoc");
        let step: &[u8] = crate::library::tests::STEP;
        let sum = crate::altium::board::model_checksum(step) as i32 + i32::from(bad);
        // Rebuild the board with the model's storages added.
        let c = ryu_cfb::Cfb::parse(&std::fs::read(&bp).unwrap()).unwrap();
        let mut b = ryu_cfb::testing::Builder::default();
        for (path, _) in c.walk() {
            if let Ok(bytes) = c.stream(&path) {
                b.stream(&path, &bytes);
            }
        }
        b.stream(
            "Models/Data",
            &props_data(&[&format!(
                "|ID={{M1}}|NAME=r0402.step|EMBED=TRUE|CHECKSUM={sum}"
            )]),
        );
        b.stream(
            "Models/0",
            &miniz_oxide::deflate::compress_to_vec_zlib(step, 6),
        );
        let mut body = crate::altium::pcblib::tests::body(
            57,
            "|MODELID={M1}|MODEL.EMBED=TRUE|MODEL.2D.X=1000mil|MODEL.2D.Y=500mil",
        );
        body[12..14].copy_from_slice(&0u16.to_le_bytes());
        b.stream("ComponentBodies6/Data", &body);
        std::fs::write(&bp, b.build()).unwrap();
        p
    }

    #[test]
    fn a_boards_embedded_model_goes_with_its_footprint() {
        let dir = tempfile::tempdir().unwrap();
        let p = with_model(dir.path(), false);
        let (m, _) = read(&p, &Job::default()).unwrap();
        let lf = &m.library.footprints["b R0402"];
        assert_eq!(lf.models.len(), 1);
        assert_eq!(lf.footprint.models.len(), 1);
        assert_eq!(&*lf.models[0].0, crate::library::tests::STEP);
        assert_eq!(lf.models[0].1, "r0402.step");
        let dir = tempfile::tempdir().unwrap();
        let p = with_model(dir.path(), true);
        let e = read(&p, &Job::default()).unwrap_err();
        assert_eq!(e.code, Code::ImportUnreadable);
        assert_eq!(e.details["reason"], "model_checksum");
    }

    /// A pad of component `comp` on `net`, numbered `name`.
    fn pad_on(name: &str, at: [i32; 2], comp: u16, net: u16) -> Vec<u8> {
        let mut p =
            crate::altium::pcblib::tests::pad(name, 1, at, [100_000, 100_000], 0, 2, false, None);
        // The main block: after the id, three string blocks and a block.
        let m = 1 + (5 + name.len()) + 5 + 9 + 5 + 4;
        p[m + 3..m + 5].copy_from_slice(&net.to_le_bytes());
        p[m + 7..m + 9].copy_from_slice(&comp.to_le_bytes());
        p
    }

    #[test]
    fn a_board_alone_is_a_design_of_its_own() {
        use crate::altium::pcb::tests::{board6, props_data, text};
        let dir = tempfile::tempdir().unwrap();
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream("Board6/Data", &props_data(&[&board6(2000, 1000)]));
        b.stream("Nets6/Data", &props_data(&["|NAME=SIG", "|NAME=GND"]));
        b.stream(
            "Components6/Data",
            &props_data(&[
                "|PATTERN=R0402|UNIQUEID=AA|X=100mil|Y=100mil|LAYER=TOP",
                "|PATTERN=R0402|UNIQUEID=BB|X=500mil|Y=100mil|LAYER=TOP",
            ]),
        );
        let mut texts = text(34, 0, [0, 0], "R1", true);
        texts.extend(text(34, 1, [0, 0], "R2", true));
        b.stream("Texts6/Data", &texts);
        let mut pads = pad_on("1", [960_000, 1_000_000], 0, 0);
        pads.extend(pad_on("2", [1_040_000, 1_000_000], 0, 1));
        pads.extend(pad_on("1", [4_960_000, 1_000_000], 1, 0));
        pads.extend(pad_on("2", [5_040_000, 1_000_000], 1, 1));
        b.stream("Pads6/Data", &pads);
        let p = dir.path().join("alone.PcbDoc");
        std::fs::write(&p, b.build()).unwrap();
        let (m, files) = read(&p, &Job::default()).unwrap();
        assert_eq!(files.len(), 1);
        let d = m.design.as_ref().unwrap();
        let root = &d.blocks[&d.root];
        assert_eq!(root.components.len(), 2);
        let by = |r: &str| root.components.values().find(|c| c.refdes == r).unwrap();
        assert_eq!(by("R1").pins["1"], by("R2").pins["1"]);
        assert_ne!(by("R1").pins["1"], by("R1").pins["2"]);
        assert_eq!(
            m.library.symbols.len(),
            1,
            "one generated symbol per footprint"
        );
        assert_eq!(m.boards.values().next().unwrap().placements.len(), 2);
        // Through import design into a project.
        let root_dir = dir.path().join("p");
        crate::project::tests::manifest(&root_dir, crate::project::ProjectKind::Design, &[]);
        let mut s = crate::session::Session::open(&root_dir).unwrap();
        let a = crate::import::request::design(
            &mut s,
            &crate::import::request::Ask {
                path: p,
                ..Default::default()
            },
            None,
            &Job::default(),
        )
        .unwrap();
        assert!(
            a["faults"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["severity"] != "error"),
            "{a}"
        );
        assert_eq!(a["boards"].as_array().unwrap().len(), 1, "{a}");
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
