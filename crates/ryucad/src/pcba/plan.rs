//! A PCBA document imported (ryueda 9.B, design 1037): the document and
//! its model files stored under `imports/`, a part `<id>-board` holding
//! one `board_blank`, a part per distinct STEP model (its bodies
//! flattened as an import of the file, so copies heal and mesh once),
//! and an assembly `<id>` placing the board at the identity and an
//! instance per placed, fitted part's model at the pose
//! `ryu_mcad::model_pose` gives, keyed by occurrence. One logged,
//! undoable change, or a dry run that writes nothing.

use crate::doc::assembly::{Instance, PcbaUsage, Pose, Rev};
use crate::doc::files::{Feature, PartKind};
use crate::doc::id::Id;
use crate::doc::import::FileRef;
use crate::doc::project::{IMPORTS, ImportFile, PDM_CONFIG};
use crate::error::{Code, Error, Result};
use crate::import::plan::{self, Planned};
use crate::import::{Ask, free, id_from};
use ryu_mcad as mcad;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// Whether `bytes` are a PCBA document: its `kind`, whatever else it
/// holds (a broken one is still refused as a PCBA, not as STEP).
pub fn is_pcba(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|v| {
            v.get("kind")
                .and_then(Value::as_str)
                .map(|k| k == mcad::KIND)
        })
        .unwrap_or(false)
}

/// One distinct STEP model: its bytes as stored, and the part it makes.
pub(crate) struct ModelPart {
    pub(crate) stored: String,
    pub(crate) file: ImportFile,
    pub(crate) part: Id,
    /// Its file is already stored.
    pub(crate) reused: bool,
    /// Its part is new (an update reuses the part a model already has).
    pub(crate) made: bool,
}

/// Every distinct STEP model the document names, read from beside it in
/// `dir` and checked against its BLAKE3, with the part it makes: the
/// part `existing` gives its BLAKE3, or a new one. A `Ryucad` model's
/// part must be the project's.
pub(crate) fn models_of(
    project: &crate::doc::project::Project,
    root: &Path,
    doc: &mcad::Pcba,
    dir: &Path,
    path: &str,
    existing: &BTreeMap<String, Id>,
) -> Result<BTreeMap<String, ModelPart>> {
    let mut models: BTreeMap<String, ModelPart> = BTreeMap::new();
    let taken_import = |s: &str| {
        project.imports.contains_key(&format!("{IMPORTS}/{s}.step"))
            || root.join(format!("{IMPORTS}/{s}.step")).exists()
    };
    let taken_part = |s: &str| Id::parse(s, "part").is_ok_and(|id| project.parts.contains_key(&id));
    let mut fresh_ids: Vec<String> = Vec::new();
    for (occ, part) in &doc.parts {
        for (i, m) in part.models.iter().enumerate() {
            match &m.model {
                mcad::ModelRef::Step { file: f, blake3 } => {
                    if models.contains_key(blake3) {
                        continue;
                    }
                    // Beside the document, or a file the project holds.
                    let held = || {
                        project
                            .imports
                            .values()
                            .find(|x| &x.blake3 == blake3)
                            .map(|x| x.bytes.to_vec())
                    };
                    let Some(b) = std::fs::read(dir.join(f)).ok().or_else(held) else {
                        return Err(Error::new(
                            Code::PcbaModelMissing,
                            format!("{occ}'s model {f} isn't beside {path}"),
                        )
                        .with("occurrence", occ)
                        .with("file", f));
                    };
                    let mf = ImportFile::new(b);
                    if &mf.blake3 != blake3 {
                        return Err(Error::new(
                            Code::PcbaModelChanged,
                            format!("{f} isn't the model {path} names"),
                        )
                        .with("occurrence", occ)
                        .with("file", f)
                        .with("expected", blake3)
                        .with("found", &mf.blake3));
                    }
                    let name = part.footprint.rsplit('/').next().unwrap_or("model");
                    let base =
                        id_from(name).unwrap_or_else(|| Id::parse("model", "part").expect("an ID"));
                    let (stored, reused) =
                        match project.imports.iter().find(|(_, x)| x.blake3 == mf.blake3) {
                            Some((p, _)) => (p.clone(), true),
                            None => {
                                let id = free(&base, |s| {
                                    taken_import(s) || fresh_ids.iter().any(|x| x == s)
                                });
                                fresh_ids.push(id.to_string());
                                (format!("{IMPORTS}/{id}.step"), false)
                            }
                        };
                    let (pid, made) = match existing.get(blake3) {
                        Some(p) => (p.clone(), false),
                        None => (
                            free(&base, |s| {
                                taken_part(s) || models.values().any(|m| m.part.as_str() == s)
                            }),
                            true,
                        ),
                    };
                    models.insert(
                        blake3.clone(),
                        ModelPart {
                            stored,
                            file: mf,
                            part: pid,
                            reused,
                            made,
                        },
                    );
                }
                mcad::ModelRef::Ryucad {
                    part: p,
                    project: pr,
                    rev,
                } => {
                    // An instance takes the working part or a label; a Git
                    // revision would be placed as the working part unsaid.
                    let label = rev.strip_prefix("label:").is_some_and(|l| !l.is_empty());
                    if rev != "working" && !label {
                        let token = occ.replace('~', "~0").replace('/', "~1");
                        return Err(Error::new(
                            Code::PcbaUnreadable,
                            format!("{occ}'s model asks for rev {rev:?}: ryucad places `working` or `label:<L>`"),
                        )
                        .with("pointer", format!("/parts/{token}/models/{i}/model/ryucad/rev")));
                    }
                    let known =
                        Id::parse(p, "part").is_ok_and(|id| project.parts.contains_key(&id));
                    if !known {
                        return Err(Error::new(
                            Code::PcbaPartNotFound,
                            format!("{occ}'s model is part {p}, which this project hasn't"),
                        )
                        .with("occurrence", occ)
                        .with("project", pr)
                        .with("part", p));
                    }
                }
            }
        }
    }
    Ok(models)
}

/// The new model parts' plans: each file's bodies flattened, solid. A
/// file with no body to import (`import_body_missing`) makes no part: it
/// leaves `models`, so its placements get no instance, and warns
/// `pcba_model_empty` with the occurrences it would have placed (ryueda
/// 9.D: the smoke library's KiCad stub). The board and the rest import.
pub(crate) fn plan_models(
    doc: &mcad::Pcba,
    models: &mut BTreeMap<String, ModelPart>,
    pdm: bool,
) -> Result<(Vec<Planned>, Vec<Value>)> {
    let mut planned = Vec::new();
    let mut empty = Vec::new();
    for (b3, m) in models.iter().filter(|(_, m)| m.made) {
        let opened =
            crate::import::opened(&m.file).map_err(|e| crate::import::unreadable(&m.stored, &e))?;
        let fref = FileRef {
            path: m.stored.clone(),
            blake3: m.file.blake3.clone(),
        };
        let stem = Path::new(&m.stored)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let none = |_: &str| false;
        let planned_one = plan::Flat {
            opened: &opened,
            file: &fref,
            stem: &stem,
            part: Some(m.part.clone()),
            taken: &none,
            pdm,
            mode: None,
            cross: None,
        }
        .plan();
        match planned_one {
            Ok(p) => planned.push(p),
            Err(e) if e.code == Code::ImportBodyMissing => empty.push(b3.clone()),
            Err(e) => return Err(e),
        }
    }
    let mut warnings = Vec::new();
    for b3 in empty {
        models.remove(&b3);
        let occurrences: Vec<&String> = doc
            .parts
            .iter()
            .filter(|(_, p)| {
                p.models.iter().any(
                    |m| matches!(&m.model, mcad::ModelRef::Step { blake3, .. } if *blake3 == b3),
                )
            })
            .map(|(occ, _)| occ)
            .collect();
        warnings
            .push(json!({"code": "pcba_model_empty", "blake3": b3, "occurrences": occurrences}));
    }
    Ok((planned, warnings))
}

/// A model's rigid pose as an instance's.
pub(crate) fn pose(p: &mcad::Pose) -> Pose {
    let r = p.r;
    Pose {
        origin_m: p.t,
        z: [r[0][2], r[1][2], r[2][2]],
        x: [r[0][0], r[1][0], r[2][0]],
    }
    .snapped()
}

/// An instance's ID for occurrence `occ`'s `n`th model (from 0).
pub(crate) fn instance_id(occ: &str, n: usize) -> Id {
    let base = id_from(occ).unwrap_or_else(|| Id::parse("part", "feature").expect("an ID"));
    if n == 0 {
        base
    } else {
        Id::parse(&format!("{base}-{}", n + 1), "feature").unwrap_or(base)
    }
}

/// `import` of a PCBA document at `source`, its bytes read.
pub fn import(
    session: &mut crate::session::Session,
    ask: &Ask,
    source: &Path,
    bytes: Vec<u8>,
) -> Result<Value> {
    let root = session.root().to_path_buf();
    let doc = super::blank::read(&bytes, &ask.path)?;
    let file = ImportFile::new(bytes);
    crate::config::check_project_revision(&root, ask.expected.as_deref())?;
    let project = session.project();
    let dir = source.parent().unwrap_or(Path::new("."));
    let mut models = models_of(project, &root, &doc, dir, &ask.path, &BTreeMap::new())?;
    let taken_part = |s: &str| Id::parse(s, "part").is_ok_and(|id| project.parts.contains_key(&id));
    // The document's own stored name.
    let stem = source
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".pcba.json"))
        .and_then(id_from)
        .unwrap_or_else(|| Id::parse("board", "file").expect("an ID"));
    let (stored, reused) = match project
        .imports
        .iter()
        .find(|(_, f)| f.blake3 == file.blake3)
    {
        Some((p, _)) => (p.clone(), true),
        None => {
            let id = free(&stem, |s| {
                project
                    .imports
                    .contains_key(&format!("{IMPORTS}/{s}.pcba.json"))
                    || root.join(format!("{IMPORTS}/{s}.pcba.json")).exists()
            });
            (format!("{IMPORTS}/{id}.pcba.json"), false)
        }
    };
    let asm = match &ask.part {
        Some(p) => crate::part::part_id(p)?,
        None => free(&stem, |s| {
            taken_part(s) || models.values().any(|m| m.part.as_str() == s)
        }),
    };
    if project.parts.contains_key(&asm) {
        return Err(
            Error::new(Code::DuplicateId, format!("part {asm} already exists")).with("part", &asm),
        );
    }
    let board = free(
        &Id::parse(&format!("{asm}-board"), "part").unwrap_or(asm.clone()),
        |s| taken_part(s) || models.values().any(|m| m.part.as_str() == s),
    );
    let pdm = root.join(PDM_CONFIG).is_file();
    // The model parts: each file's bodies flattened, solid.
    let (mut planned, empty) = plan_models(&doc, &mut models, pdm)?;
    // The board.
    let blank = Id::parse("blank", "feature").expect("an ID");
    planned.push(Planned {
        part: board.clone(),
        new: true,
        kind: PartKind::Part,
        definition: None,
        features: vec![(
            blank,
            Feature::BoardBlank(crate::doc::blank::BoardBlank {
                file: FileRef {
                    path: stored.clone(),
                    blake3: file.blake3.clone(),
                },
            }),
        )],
        removed: vec![],
        properties: BTreeMap::new(),
        props_of: None,
    });
    // The assembly.
    let (features, dnp, scaled) = instances(&doc, &stored, &board, &models);
    let warnings: Vec<Value> = empty.into_iter().chain(scaled).collect();
    planned.push(Planned {
        part: asm.clone(),
        new: true,
        kind: PartKind::Assembly,
        definition: None,
        features,
        removed: vec![],
        properties: BTreeMap::new(),
        props_of: None,
    });
    let mut writes = plan::writes(project, &planned)?;
    if !reused {
        writes.insert(stored.clone(), Some(file.bytes.to_vec()));
    }
    for m in models.values().filter(|m| !m.reused) {
        writes.insert(m.stored.clone(), Some(m.file.bytes.to_vec()));
    }
    let head = json!({
        "document": {"path": stored, "blake3": file.blake3, "reused": reused},
        "assembly": asm,
        "board": board,
        "models": models.values().map(|m| json!({"part": m.part, "file": m.stored})).collect::<Vec<_>>(),
        "dnp": dnp,
    });
    if ask.dry_run {
        let mut s = session.proposed(&writes)?;
        let parts = crate::import::report_parts(&mut s, None, &planned)?;
        let heights = heights(&mut s, &doc, &models)?;
        return Ok(answer(head, parts, heights, warnings, true));
    }
    session.job().check()?;
    session.job().writing();
    plan::apply(&root, &writes)?;
    crate::drivers::write_attributes(&root)?;
    session.reload()?;
    let parts = crate::import::report_parts(session, None, &planned)?;
    let heights = heights(session, &doc, &models)?;
    Ok(answer(head, parts, heights, warnings, false))
}

/// The assembly's instances: the board at the identity, then each fitted
/// part's models; the DNP parts' occurrences; the scaled models' warnings.
pub(crate) fn instances(
    doc: &mcad::Pcba,
    stored: &str,
    board: &Id,
    models: &BTreeMap<String, ModelPart>,
) -> (Vec<(Id, Feature)>, Vec<String>, Vec<Value>) {
    let mut features = vec![(
        Id::parse("board", "feature").expect("an ID"),
        Feature::Instance(Instance {
            part: board.clone(),
            rev: Rev::Working,
            pose: Pose::IDENTITY,
            fixed: true,
            import: None,
            pcba: None,
        }),
    )];
    let (mut dnp, mut warnings) = (Vec::new(), Vec::new());
    // Every ID given so far: occurrences `s1/u1` and `s1-u1`, one named
    // `board`, or a second model's `u1-2` beside an occurrence `u1-2`
    // would otherwise name one file and the later overwrite the earlier.
    let mut taken: std::collections::BTreeSet<String> = ["board".to_owned()].into();
    let frame = doc.frame.as_ref().map(mcad::frame_pose);
    for (occ, p) in &doc.parts {
        if p.dnp {
            dnp.push(occ.clone());
            continue;
        }
        for (n, m) in p.models.iter().enumerate() {
            let Some(at) = mcad::model_pose(p, m, doc.board.thickness_nm) else {
                warnings.push(json!({"code": "pcba_model_scaled", "occurrence": occ, "footprint": p.footprint}));
                continue;
            };
            let at = match &frame {
                Some(f) => f.after(&at),
                None => at,
            };
            let (part, rev) = match &m.model {
                mcad::ModelRef::Step { blake3, .. } => match models.get(blake3) {
                    Some(mp) => (mp.part.clone(), Rev::Working),
                    None => continue,
                },
                mcad::ModelRef::Ryucad { part, rev, .. } => {
                    let Ok(id) = Id::parse(part, "part") else {
                        continue;
                    };
                    // `models_of` refused any other rev.
                    let rev = rev
                        .strip_prefix("label:")
                        .map(|l| Rev::Label(l.to_owned()))
                        .unwrap_or(Rev::Working);
                    (id, rev)
                }
            };
            let id = free(&instance_id(occ, n), |s| taken.contains(s));
            taken.insert(id.to_string());
            features.push((
                id,
                Feature::Instance(Instance {
                    part,
                    rev,
                    pose: pose(&at),
                    fixed: true,
                    import: None,
                    pcba: Some(PcbaUsage {
                        file: stored.to_owned(),
                        occurrence: occ.clone(),
                    }),
                }),
            ));
        }
    }
    if let Some(f) = &frame
        && let Feature::Instance(i) = &mut features[0].1
    {
        i.pose = pose(f);
    }
    (features, dnp, warnings)
}

/// Each model part's height above the board's top face and below its
/// bottom face, nanometres rounded outwards, over every fitted placement
/// of it: its shown bodies' extent along the board's normal, placed by
/// `model_pose` in the board's own frame. A placement whose extent
/// can't be bounded marks the part `uncertain`.
pub(crate) fn heights(
    s: &mut crate::session::Session,
    doc: &mcad::Pcba,
    models: &BTreeMap<String, ModelPart>,
) -> Result<Value> {
    use ryukei::geom::UnitVector3;
    use ryukei::measure::{Entity, ExtentOptions, extent};
    let mut out = serde_json::Map::new();
    for mp in models.values() {
        let p = s.project().part(&mp.part)?.clone();
        let solids = crate::solid::Solids::of(&p);
        let built = s.rebuilt(&mp.part)?;
        let bodies: Vec<_> = built
            .shown(&solids)
            .into_iter()
            .filter_map(|x| x.state.map(|(_, b)| std::sync::Arc::clone(b)))
            .collect();
        let (mut above, mut below, mut uncertain, mut placed) = (0i64, 0i64, false, false);
        let mut turns: BTreeMap<Vec<u64>, Option<(f64, f64)>> = BTreeMap::new();
        for part in doc.parts.values().filter(|p| !p.dnp) {
            for m in &part.models {
                if !matches!(&m.model, mcad::ModelRef::Step { blake3, .. } if *blake3 == mp.file.blake3)
                {
                    continue;
                }
                let Some(at) = mcad::model_pose(part, m, doc.board.thickness_nm) else {
                    continue;
                };
                placed = true;
                // A placement's extent along z is its turn's, moved by its
                // z: each turn is measured once (a board turns its parts a
                // few ways).
                let key: Vec<u64> = at.r.iter().flatten().map(|v| v.to_bits()).collect();
                if !turns.contains_key(&key) {
                    let rigid = crate::assembly::pose_rigid(&pose(&mcad::Pose {
                        r: at.r,
                        t: [0.0; 3],
                    }))?;
                    let mut span: Option<(f64, f64)> = None;
                    for b in &bodies {
                        match extent(
                            (&b.body, Entity::Body, &rigid),
                            UnitVector3::Z,
                            &ExtentOptions::default(),
                        ) {
                            Ok(e) => {
                                let lo = e.min.value() - e.min.bound();
                                let hi = e.max.value() + e.max.bound();
                                span = Some(match span {
                                    Some((a, b)) => (a.min(lo), b.max(hi)),
                                    None => (lo, hi),
                                });
                            }
                            Err(_) => uncertain = true,
                        }
                    }
                    turns.insert(key.clone(), span);
                }
                if let Some((lo, hi)) = turns[&key] {
                    let z = at.t[2];
                    above = above.max(up((hi + z) * 1e9));
                    below = below.max(up(-(lo + z) * 1e9 - doc.board.thickness_nm as f64));
                }
            }
        }
        if !placed {
            continue;
        }
        let mut h = json!({"above_nm": above.max(0), "below_nm": below.max(0)});
        if uncertain {
            h["uncertain"] = json!(true);
        }
        out.insert(mp.part.to_string(), h);
    }
    Ok(Value::Object(out))
}

/// `v` nanometres rounded up, but a whole number blurred by the metres'
/// rounding (3 mm is 3000000.0000000005 nm) is that number.
fn up(v: f64) -> i64 {
    let r = v.round();
    if (v - r).abs() < 1e-3 {
        r as i64
    } else {
        v.ceil() as i64
    }
}

pub(crate) fn answer(
    head: Value,
    parts: Vec<Value>,
    heights: Value,
    warnings: Vec<Value>,
    dry_run: bool,
) -> Value {
    let mut v = json!({"pcba": head, "parts": parts, "heights": heights, "dry_run": dry_run});
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    v
}
