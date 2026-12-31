//! A board's mechanical description (ryueda 9.B, design 1037): the PCBA
//! document `board mcad` writes for ryucad to import. The effective
//! outline (edge cuts included), the stackup's thickness, the holes
//! (vias only when asked), and every placed occurrence with its
//! footprint's models and their transforms as written: no geometry is
//! evaluated here (`ryu_mcad::model_pose` does that, for both products).

use super::load::BoardFiles;
use super::occ::Occ;
use super::shapes::{BoardShapes, HoleOf};
use crate::error::Result;
use crate::footprint::Model;
use crate::project::Project;
use ryu_board::geom::{Contour, Dir, Edge, Point};
use ryu_board::model::Polarity;
use ryu_board::shape::Piece;
use ryu_copper::layout::HoleShape;
use ryu_mcad as mcad;
use std::collections::BTreeMap;

/// A model file to copy beside the document: its path in the project
/// and its BLAKE3 (`models/<blake3>.step`), and where its bytes are: a
/// file of a working tree, or a pinned library's snapshot (#1477).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFile {
    pub path: String,
    pub blake3: String,
    /// The bytes, when the footprint came from a pinned snapshot.
    pub bytes: Option<std::sync::Arc<[u8]>>,
    /// Why the file isn't the model the footprint names, where it isn't.
    pub damaged: Option<(crate::error::Code, String)>,
    /// The first part and footprint that name it, for a finding.
    pub occurrence: String,
    pub footprint: String,
}

/// The board `b`'s PCBA document, and the model files it names.
pub fn document(
    p: &Project,
    b: &BoardFiles,
    s: &BoardShapes,
    occs: &[Occ],
    vias: bool,
    version: &str,
) -> Result<(mcad::Pcba, Vec<ModelFile>)> {
    let file = super::cmd::board_of(b)?;
    let (outline, cutouts) = outline(s);
    let mut files = BTreeMap::new();
    let mut parts = BTreeMap::new();
    let mut left_out = Vec::new();
    for o in occs {
        let Some(fref) = &o.footprint_ref else {
            continue;
        };
        let Some(f) = o.footprint else {
            left_out.push(mcad::LeftOut {
                occurrence: o.reference.clone(),
                designator: o.label().to_owned(),
                why: "footprint_unreadable".into(),
            });
            continue;
        };
        let Some(pl) = b
            .placements
            .get(&o.reference)
            .and_then(|l| l.item.as_ref().ok())
        else {
            left_out.push(mcad::LeftOut {
                occurrence: o.reference.clone(),
                designator: o.label().to_owned(),
                why: "unplaced".into(),
            });
            continue;
        };
        // The models are in the library the footprint came from (#1477):
        // a pinned component's snapshot (its bytes kept), else a
        // library's working tree.
        let home = o.home.or_else(|| {
            fref.strip_prefix("lib/")
                .and_then(|r| r.split('/').next())
                .and_then(|alias| p.library(alias).ok())
        });
        let base = home.map(|l| l.base.clone()).unwrap_or_default();
        let models = f
            .models
            .iter()
            .map(|m| mcad::Model {
                model: match &m.model {
                    Model::Step(st) => {
                        let name = st.path.rsplit('/').next().unwrap_or(&st.path);
                        let found = home.and_then(|l| l.models.get(name));
                        let bytes = found.and_then(|m| m.bytes.clone());
                        let damaged = found.and_then(|m| {
                            if m.blake3 != st.blake3 {
                                let why = "isn't the file the footprint was written against";
                                return Some((
                                    crate::error::Code::ModelFileChanged,
                                    why.to_owned(),
                                ));
                            }
                            let why = m.unreadable.as_ref()?;
                            Some((
                                crate::error::Code::ModelUnreadable,
                                format!("isn't STEP: {why}"),
                            ))
                        });
                        files.entry(st.blake3.clone()).or_insert_with(|| ModelFile {
                            path: crate::source::join(&base, &st.path),
                            blake3: st.blake3.clone(),
                            bytes,
                            damaged,
                            occurrence: o.reference.clone(),
                            footprint: fref.clone(),
                        });
                        mcad::ModelRef::Step {
                            file: format!("models/{}.step", st.blake3),
                            blake3: st.blake3.clone(),
                        }
                    }
                    Model::Ryucad(r) => mcad::ModelRef::Ryucad {
                        project: r.project.clone(),
                        part: r.part.clone(),
                        rev: r.rev.clone(),
                    },
                },
                offset_nm: m.offset_nm,
                rotation_mdeg: m.rotation_mdeg,
                scale_ppm: m.scale_ppm,
            })
            .collect();
        parts.insert(
            o.reference.clone(),
            mcad::Part {
                designator: o.label().to_owned(),
                value: o.value.clone().unwrap_or_default(),
                footprint: fref.clone(),
                at: pl.at,
                rotation_mdeg: i64::from(ryu_board::geom::Mdeg::new(pl.rotation_mdeg).get()),
                side: if pl.side.is_top() {
                    mcad::Side::Top
                } else {
                    mcad::Side::Bottom
                },
                dnp: o.dnp,
                models,
            },
        );
    }
    let mut holes: Vec<mcad::Hole> = s
        .holes
        .iter()
        .filter(|h| vias || !matches!(h.of, HoleOf::Via(_)))
        .map(|h| {
            let (key, kind) = match &h.of {
                HoleOf::Pad { occ, pad } => (format!("pad/{occ}/{pad}"), mcad::HoleKind::Pad),
                HoleOf::Via(id) => (format!("via/{id}"), mcad::HoleKind::Via),
                HoleOf::Hole(id) => (format!("hole/{id}"), mcad::HoleKind::Hole),
            };
            let (at, to, d) = match &h.shape {
                HoleShape::Round { at, d } => (*at, None, *d),
                HoleShape::Slot { a, b, d } => (*a, Some([b.x, b.y]), *d),
            };
            mcad::Hole {
                key,
                at: [at.x, at.y],
                to,
                drill_nm: d,
                plated: h.plated,
                kind,
            }
        })
        .collect();
    holes.sort_by(|a, b| a.key.cmp(&b.key));
    holes.dedup_by(|a, b| a.key == b.key);
    let libraries = p
        .libraries
        .iter()
        .filter_map(|(alias, l)| Some((alias.clone(), l.as_ref().ok()?.revision.clone())))
        .collect();
    let doc = mcad::Pcba {
        source: mcad::Source {
            project: p.manifest.project.to_string(),
            board: b.id.to_string(),
            name: file.name.clone(),
            board_revision: b.revision.clone(),
            project_revision: p.revision.clone(),
            libraries,
            ryueda: version.to_owned(),
        },
        // Where an envelope put the board in its MCAD part (ryueda 9.C).
        frame: file.mcad.as_ref().map(|m| m.frame.clone()),
        board: mcad::Bare {
            outline,
            cutouts,
            thickness_nm: super::stackup::of(&p.presets, file).thickness(),
            holes,
            vias,
        },
        parts,
        left_out,
    };
    Ok((doc, files.into_values().collect()))
}

/// `board.mcad`: the board's PCBA document and its model files, or with
/// `check` (a document's path) whether it is what would be written now.
/// Whether `project`, relative to the project at `root`, leaves the
/// repository: the Git top level above `root` when there is one, else
/// `root` itself. Judged lexically (`..` taken off a name), so a link
/// isn't followed.
pub fn outside(root: &std::path::Path, project: &str) -> bool {
    let top = root
        .ancestors()
        .find(|a| a.join(".git").exists())
        .unwrap_or(root);
    leaves(top, root, project)
}

/// Whether `project`, relative to `root`, leaves `top`, lexically.
fn leaves(top: &std::path::Path, root: &std::path::Path, project: &str) -> bool {
    use std::path::Component;
    let mut at: Vec<Component> = root.components().collect();
    for c in std::path::Path::new(project).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if at.pop().is_none() {
                    return true;
                }
            }
            Component::Normal(_) => at.push(c),
            Component::RootDir | Component::Prefix(_) => return true,
        }
    }
    let path: std::path::PathBuf = at.iter().collect();
    !path.starts_with(top)
}

pub fn run(
    session: &mut crate::session::Session,
    board: &str,
    vias: bool,
    check: Option<&str>,
    version: &str,
) -> Result<serde_json::Value> {
    use crate::error::{Code, Error};
    use serde_json::json;
    let id = super::cmd::find(session.project(), board)?.id.clone();
    super::cmd::refuse_unreadable(session.project(), &session.project().boards[&id])?;
    // From scratch, as what writes files is (#2170).
    let checked = session.board_check_whole(&id)?;
    let p = session.project();
    let b = &p.boards[&id];
    let file = super::cmd::board_of(b)?;
    let (_, occs) = super::occ::occurrences(p, &file.design)?;
    let (doc, files) = document(p, b, &checked.shapes, &occs, vias, version)?;
    // A ryucad model's project folder, judged where the disk is: inside
    // the repository, and there.
    for (occ, part) in &doc.parts {
        for m in &part.models {
            if let mcad::ModelRef::Ryucad { project, .. } = &m.model
                && outside(&p.root, project)
            {
                return Err(Error::new(
                    Code::ModelProjectMissing,
                    format!(
                        "{}'s model names {project}, which leaves this repository",
                        part.designator
                    ),
                )
                .with("occurrence", occ)
                .with("project", project)
                .with("reason", "outside"));
            }
            if let mcad::ModelRef::Ryucad { project, .. } = &m.model
                && !p.root.join(project).is_dir()
            {
                return Err(Error::new(
                    Code::ModelProjectMissing,
                    format!(
                        "{}'s model names {project}, which isn't a folder beside this project",
                        part.designator
                    ),
                )
                .with("occurrence", occ)
                .with("project", project)
                .with("reason", "missing"));
            }
        }
    }
    let text = mcad::to_text(&doc);
    if let Some(path) = check {
        let old = std::fs::read(path).map_err(|e| Error::io(std::path::Path::new(path), &e))?;
        let mut was: serde_json::Value = serde_json::from_slice(&old).map_err(|e| {
            Error::new(Code::InvalidParam, format!("{path} isn't JSON: {e}")).with("param", "check")
        })?;
        let mut now: serde_json::Value = serde_json::from_str(&text).expect("canonical JSON");
        for v in [&mut was, &mut now] {
            if let Some(src) = v.get_mut("source").and_then(|s| s.as_object_mut()) {
                src.remove("ryueda");
            }
        }
        let mut differs = Vec::new();
        diff("", &was, &now, &mut differs);
        if !differs.is_empty() {
            return Err(Error::new(
                Code::McadStale,
                format!(
                    "{path} isn't what board mcad writes now: {}",
                    differs.join(", ")
                ),
            )
            .with("differs", &differs));
        }
        return Ok(json!({"board": format!("board/{id}"), "current": true}));
    }
    let stem = super::file_stem(&file.name, &id, &super::other_stems(p, &id));
    // Each model: a working tree's file by its path, a pinned snapshot's
    // by its text (#1477: Part 21 is text), or by its bytes in hex when
    // they aren't UTF-8 (a Latin-1 name), and one in neither a
    // `pcba_model_missing` finding naming its part, footprint and model,
    // not an I/O error when the CLI copies it.
    let mut models: Vec<serde_json::Value> = Vec::new();
    let mut findings: Vec<serde_json::Value> = Vec::new();
    for m in &files {
        let at = p.root.join(&m.path);
        // It goes along as it is, but not without a word (#2746).
        if let Some((code, why)) = &m.damaged {
            findings.push(json!({
                "code": code,
                "severity": "warning",
                "message": format!(
                    "{}'s footprint {} names the model {}, which {why}",
                    m.occurrence, m.footprint, m.path
                ),
                "details": {"occurrence": m.occurrence, "footprint": m.footprint,
                    "file": format!("models/{}.step", m.blake3), "model": m.path},
            }));
        }
        if let Some(b) = &m.bytes {
            models.push(match std::str::from_utf8(b) {
                Ok(t) => json!({"path": m.path, "blake3": m.blake3, "text": t}),
                Err(_) => json!({"path": m.path, "blake3": m.blake3, "hex": hex(b)}),
            });
        } else if at.is_file() {
            models.push(json!({"path": m.path, "blake3": m.blake3,
                               "source": at.to_string_lossy()}));
        } else {
            let e = Error::new(
                Code::PcbaModelMissing,
                format!(
                    "{}'s footprint {} names the model {}, which isn't in its library; \
                     the document names it and ryucad's import will miss it",
                    m.occurrence, m.footprint, m.path
                ),
            )
            .with("occurrence", &m.occurrence)
            .with("file", format!("models/{}.step", m.blake3))
            .with("footprint", &m.footprint)
            .with("model", &m.path);
            findings.push(json!({
                "code": e.code,
                "severity": "warning",
                "message": e.message,
                "details": e.details,
            }));
        }
    }
    Ok(json!({
        "board": format!("board/{id}"),
        "file_name": format!("{stem}.pcba.json"),
        "document": text,
        "models": models,
        "findings": findings,
        "counts": {
            "parts": doc.parts.len(),
            "models": files.len(),
            "holes": doc.board.holes.len(),
            "left_out": doc.left_out.len(),
        },
    }))
}

/// `b` in lowercase hex, two digits a byte.
pub fn hex(b: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(2 * b.len());
    for &x in b {
        s.push(char::from(DIGITS[usize::from(x >> 4)]));
        s.push(char::from(DIGITS[usize::from(x & 15)]));
    }
    s
}

/// [`hex`]'s bytes again, `None` when `s` isn't pairs of hex digits.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let d = |c: u8| {
        char::from(c)
            .to_digit(16)
            .and_then(|v| u8::try_from(v).ok())
    };
    let (pairs, rest) = s.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|[a, b]| Some((d(*a)? << 4) | d(*b)?))
        .collect()
}

/// The JSON pointers where `a` and `b` differ, at most 16.
fn diff(at: &str, a: &serde_json::Value, b: &serde_json::Value, out: &mut Vec<String>) {
    use serde_json::Value;
    if out.len() >= 16 || a == b {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys {
                let tok = k.replace('~', "~0").replace('/', "~1");
                diff(
                    &format!("{at}/{tok}"),
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (u, v)) in x.iter().zip(y).enumerate() {
                diff(&format!("{at}/{i}"), u, v, out);
            }
        }
        _ => out.push(if at.is_empty() {
            "/".into()
        } else {
            at.to_owned()
        }),
    }
}

/// The effective outline (`s.outline`, edge cuts included) as the
/// document's contours: its outer contour, then its holes.
fn outline(s: &BoardShapes) -> (mcad::Contour, Vec<mcad::Contour>) {
    let region = s
        .outline
        .parts
        .iter()
        .find_map(|p| match (&p.piece, p.polarity) {
            (Piece::Region(r), Polarity::Positive) => Some(r),
            _ => None,
        });
    match region {
        Some(r) => (contour(&r.outer), r.holes.iter().map(contour).collect()),
        None => (
            mcad::Contour {
                start: [0, 0],
                edges: vec![],
            },
            vec![],
        ),
    }
}

/// A contour as the document writes one: lines, and arcs by their
/// midpoint (a full circle as two halves).
fn contour(c: &Contour) -> mcad::Contour {
    let edges = c.edges();
    let start = edges.first().map(|e| e.start()).unwrap_or(Point::new(0, 0));
    let mut out = Vec::new();
    for e in edges {
        match e {
            Edge::Segment(s) => out.push(mcad::Edge::Line { to: [s.b.x, s.b.y] }),
            Edge::Arc(a) if a.start == a.end => {
                let anti = Point::new(2 * a.centre.x - a.start.x, 2 * a.centre.y - a.start.y);
                for (from, to) in [(a.start, anti), (anti, a.end)] {
                    out.push(mcad::Edge::Arc {
                        mid: mid(from, to, a.centre, a.dir),
                        to: [to.x, to.y],
                    });
                }
            }
            Edge::Arc(a) => out.push(mcad::Edge::Arc {
                mid: mid(a.start, a.end, a.centre, a.dir),
                to: [a.end.x, a.end.y],
            }),
        }
    }
    mcad::Contour {
        start: [start.x, start.y],
        edges: out,
    }
}

/// The point halfway along the arc from `a` to `b` about `c`, turning
/// `dir`, on its circle, rounded to the nanometre (deterministic:
/// `ryu-math`'s `atan2` and `sin_cos`).
fn mid(a: Point, b: Point, c: Point, dir: Dir) -> [i64; 2] {
    let (ax, ay) = ((a.x - c.x) as f64, (a.y - c.y) as f64);
    let (bx, by) = ((b.x - c.x) as f64, (b.y - c.y) as f64);
    let r = (ax * ax + ay * ay).sqrt();
    let ta = ryu_math::atan2(ay, ax);
    let tb = ryu_math::atan2(by, bx);
    let tau = 2.0 * std::f64::consts::PI;
    // The sweep from a to b in the arc's direction, in (0, 2pi].
    let mut sweep = match dir {
        Dir::Ccw => tb - ta,
        Dir::Cw => ta - tb,
    };
    while sweep <= 0.0 {
        sweep += tau;
    }
    let t = match dir {
        Dir::Ccw => ta + sweep / 2.0,
        Dir::Cw => ta - sweep / 2.0,
    };
    let (s, co) = ryu_math::sin_cos(t);
    [c.x + (r * co).round() as i64, c.y + (r * s).round() as i64]
}

#[cfg(test)]
pub(crate) mod tests {

    #[test]
    fn a_ryucad_project_may_not_leave_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let eda = repo.join("boards/eda");
        std::fs::create_dir_all(&eda).unwrap();
        // Its own repository, nearer than any above the temporary folder.
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(init.success());
        // Beside it, in the same repository: fine.
        assert!(!super::outside(&eda, "../mech"));
        assert!(!super::outside(&eda, "../../mech"));
        assert!(!super::outside(&eda, "./sub/../mech"));
        // Past the repository's top.
        assert!(super::outside(&eda, "../../../elsewhere"));
        assert!(super::outside(&eda, "../../../../../../../../.."));
        // With no repository the project's own root is the bound; whatever
        // holds the temporary folder may be a repository, so it's judged
        // against the root directly.
        let alone = dir.path().join("alone");
        assert!(super::leaves(&alone, &alone, "../x"));
        assert!(!super::leaves(&alone, &alone, "x/y"));
    }

    use super::*;
    use crate::board::shapes::tests::{placed, with_edge};

    /// Every footprint of `p` given a STEP model at `path` with `blake3`.
    pub(crate) fn with_model(p: &mut Project, path: &str, blake3: &str) {
        for lib in std::sync::Arc::make_mut(&mut p.libraries)
            .values_mut()
            .flatten()
        {
            for f in lib.footprints.values_mut() {
                if let Ok(f) = f.item.as_mut() {
                    f.models = vec![crate::footprint::Placed {
                        model: Model::Step(crate::footprint::StepModel {
                            path: path.into(),
                            blake3: blake3.into(),
                        }),
                        offset_nm: [0, 0, 100_000],
                        rotation_mdeg: [0, 0, 90_000],
                        scale_ppm: [1_000_000; 3],
                    }];
                }
            }
        }
    }

    #[test]
    fn a_placed_board_is_its_parts_holes_and_effective_outline() {
        let (_d, mut p, id) = placed();
        with_model(&mut p, "library/models/box.step", &"ab".repeat(32));
        with_edge(
            &mut p,
            serde_json::json!({"type": "rect", "start": [-200_000, -200_000], "end": [200_000, 200_000], "width_nm": 50_000}),
        );
        let b = &p.boards[&id];
        let s = crate::board::shapes::build(&p, b).unwrap();
        let file = crate::board::cmd::board_of(b).unwrap();
        let (_, occs) = crate::board::occ::occurrences(&p, &file.design).unwrap();
        let (doc, files) = document(&p, b, &s, &occs, false, "0.0.0").unwrap();
        let placed: std::collections::BTreeSet<&str> =
            s.pads.iter().map(|x| x.occurrence.as_str()).collect();
        assert_eq!(doc.parts.len(), placed.len());
        let part = doc.parts.values().next().unwrap();
        assert_eq!(
            part.models[0].model,
            mcad::ModelRef::Step {
                file: format!("models/{}.step", "ab".repeat(32)),
                blake3: "ab".repeat(32)
            }
        );
        assert_eq!(part.models[0].rotation_mdeg, [0, 0, 90_000]);
        assert_eq!(files.len(), 1, "one distinct model file");
        assert_eq!(files[0].path, "library/models/box.step");
        // Each part's edge cut is a hole in the effective outline.
        assert_eq!(doc.board.cutouts.len(), placed.len());
        assert_eq!(doc.board.thickness_nm, 1_600_000);
        assert!(!doc.board.vias);
        assert!(
            doc.board
                .holes
                .iter()
                .all(|h| h.kind != mcad::HoleKind::Via)
        );
        let text = mcad::to_text(&doc);
        assert_eq!(mcad::read(text.as_bytes()).unwrap(), doc);
    }

    #[test]
    fn an_arcs_midpoint_lies_on_it_halfway() {
        let c = Point::new(0, 0);
        assert_eq!(
            mid(
                Point::new(1_000_000, 0),
                Point::new(0, 1_000_000),
                c,
                Dir::Ccw
            ),
            [707_107, 707_107]
        );
        assert_eq!(
            mid(
                Point::new(1_000_000, 0),
                Point::new(0, 1_000_000),
                c,
                Dir::Cw
            ),
            [-707_107, -707_107]
        );
        assert_eq!(
            mid(
                Point::new(1_000_000, 0),
                Point::new(-1_000_000, 0),
                c,
                Dir::Ccw
            ),
            [0, 1_000_000]
        );
    }
}
