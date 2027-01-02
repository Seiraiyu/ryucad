//! What the window shows of the model: parts, their features in order with
//! their rebuild status, their solids, and a display mesh per solid. It is
//! built from the daemon's reports and never from the files.
//!
//! An assembly's solids are its occurrences' solids, keyed
//! `<path>/<solid>` (as entity references name them). A mesh is kept in
//! its part's frame and shared by every occurrence of its body, each
//! drawn at its own [`Pose`]: a thousand bolts are one mesh.

use crate::core::lod;
use crate::core::sketch::Drawing;
use crate::core::workspace::Made;
use ryucad::mesh::{Quality, WireBody};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// A feature as the last rebuild left it.
#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub id: String,
    /// `box`, `cylinder` and so on; `None` when the file can't be read.
    pub ty: Option<String>,
    /// Its result's hash, when it built.
    pub hash: Option<String>,
    /// What it does to solids: `join`, `cut` or `intersect`, or a
    /// boolean's `unite`, `subtract` or `intersect`; `None` for a feature
    /// that founds a solid, or makes none.
    pub operation: Option<String>,
    /// The solids it founds or acts on, by founder.
    pub solids: Vec<String>,
    /// The solids a boolean consumes.
    pub consumes: Vec<String>,
    /// A sketch's solve, when it solved.
    pub sketch: Option<SketchState>,
    /// The features it reads.
    pub uses: Vec<String>,
    /// Why it didn't build.
    pub error: Option<Value>,
    /// What an instance places, when it placed it.
    pub instance: Option<Placed>,
    /// A mate's form, connectors and state.
    pub mate: Option<MateInfo>,
    /// The copies an instance pattern places, by path (`ring:1/pin`).
    pub copies: Vec<String>,
    /// What an import reads, whether or not it built.
    pub import: Option<ImportInfo>,
    /// A pattern's or an instance pattern's form: `linear`, `circular`
    /// or `mirror`; an instance pattern's `feature` or `points` too.
    pub form: Option<String>,
    /// A following instance pattern's driver: `lid/hole-pattern`.
    pub driver: Option<String>,
    /// A datum's geometry, when it built.
    pub datum: Option<ryucad::render::DatumShape>,
    /// A shell's, offset's, mirror's or split's report as drawn: its
    /// plane and sides once it built, the faces an offset's groups move.
    pub body: Option<crate::core::bodies::BodyInfo>,
    /// A base flange's, flange's, unfold's or refold's report as the
    /// window reads it: its target, the bends it names, an unfold's flat.
    pub sheet: Option<crate::core::sheet::SheetInfo>,
    /// A draft's, move face's or replace face's report as the window
    /// reads it: a draft's neutral plane, pull, parting edges and angles,
    /// a move's line.
    pub tweak: Option<crate::core::tweaks::TweakInfo>,
    /// An insert's source, pin and count (design 521).
    pub insert: Option<InsertInfo>,
    /// A delete_body's solids.
    pub delete: Option<DeleteInfo>,
    /// A hole's canonical spec (`M6x1.0-6H THRU`), from its report.
    pub spec: Option<String>,
}

/// A cosmetic thread's row label from its report's thread, as its file
/// says it: `M10 6g`, or `M10` with no class.
pub(crate) fn cosmetic_label(f: &serde_json::Value) -> Option<String> {
    if f["type"] != "cosmetic_thread" {
        return None;
    }
    let t = &f["thread"];
    let size = t["size"].as_str()?;
    Some(match t["class"].as_str() {
        Some(c) => format!("{size} {c}"),
        None => size.to_owned(),
    })
}

impl Feature {
    /// Whether it founds the body named by its own ID: its operation is
    /// none, or `new`, as a sew's or a thicken's from a sheet reports it
    /// beside the sheets it consumes (ryucad 18).
    /// An insert founds none of its own: its solids are keyed below it
    /// (design 521).
    pub fn founds(&self) -> bool {
        self.insert.is_none()
            && self.operation.as_deref().is_none_or(|o| o == "new")
            && self.solids == [self.id.clone()]
    }

    /// A path or helix that built: one `path.get` draws.
    pub fn is_path(&self) -> bool {
        matches!(self.ty.as_deref(), Some("path" | "helix")) && self.error.is_none()
    }
}

/// An import feature's file, product, body and mode, and what healing
/// (or the reference path) did when it built.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportInfo {
    /// `imports/<name>.step`.
    pub file: String,
    pub blake3: String,
    /// The `PRODUCT`'s id and name, and its ordinal among definitions
    /// with both equal; none for a body no product reaches.
    pub product: Option<(String, String, u64)>,
    pub body: u64,
    /// Each heal count with a value (`sewn`, `merged`, …) and the largest
    /// tolerance given, in meters, when it built.
    pub heal: Vec<(String, u64)>,
    pub tolerance_m: Option<f64>,
    /// A reference import (design 364): the file's topology, shown and
    /// read, never modelled on. Else a healed solid.
    pub reference: bool,
    /// A reference's faults when it built: how many faces were laid out
    /// alone (`split_faces`), left out (`dropped_faces`) or kept as the
    /// file has them (`unoriented`), each listed only when some were.
    pub faults: Vec<(String, usize)>,
    /// Its file writes `place`: `import --flatten` made it (ryucad 25.B).
    pub flattened: bool,
}

impl ImportInfo {
    pub fn from_json(v: &Value) -> ImportInfo {
        // A reference reports `reference` where a solid reports `heal`:
        // their counts read alike, its fault lists apart.
        let reference = v["mode"] == "reference";
        let heal = if v["reference"].is_object() {
            &v["reference"]
        } else {
            &v["heal"]
        };
        let faults = ["split_faces", "dropped_faces", "unoriented"]
            .into_iter()
            .filter_map(|k| {
                let n = v["reference"][k].as_array()?.len();
                (n > 0).then(|| (k.to_owned(), n))
            })
            .collect();
        ImportInfo {
            file: text(&v["file"]),
            blake3: text(&v["blake3"]),
            product: v["product"].is_object().then(|| {
                (
                    text(&v["product"]["id"]),
                    text(&v["product"]["name"]),
                    v["product"]["ordinal"].as_u64().unwrap_or_default(),
                )
            }),
            body: v["body"].as_u64().unwrap_or_default(),
            heal: heal
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, n)| Some((k.clone(), n.as_u64()?)))
                .collect(),
            tolerance_m: heal["tolerance_m"].as_f64(),
            reference,
            faults,
            flattened: v["flattened"] == true,
        }
    }

    /// The largest tolerance healing gave, for people: `none raised`
    /// where it raised none (the report's 0), else in meters (`1e-7 m`).
    pub fn tolerance_text(&self) -> Option<String> {
        let t = self.tolerance_m?;
        Some(match t > 0.0 {
            true => format!("{t:e} m"),
            false => "none raised".to_owned(),
        })
    }

    /// The file's name: `bracket.step`.
    pub fn file_name(&self) -> &str {
        self.file.rsplit('/').next().unwrap_or(&self.file)
    }
}

/// An insert as its report gives it (design 521): its source part, its
/// pin, how many solids it founds once built, and its own warnings.
#[derive(Clone, Debug, PartialEq)]
pub struct InsertInfo {
    /// The source part's ID in its own project.
    pub part: String,
    /// Another project's ID, for a dependency's part.
    pub project: Option<String>,
    /// That dependency's name, from the marks (`deps.list`).
    pub dependency: Option<String>,
    /// Its label; `None` at `working`.
    pub label: Option<String>,
    /// How many solids it founds, once built.
    pub count: Option<u64>,
    /// Its own warnings' codes (`insert_source_failed`, `insert_obsolete`).
    pub warnings: Vec<String>,
    /// The source's newer official label, when the tree knows of one.
    pub behind: Option<String>,
}

impl InsertInfo {
    /// From a feature's report object, if it is an insert's.
    pub fn from_report(f: &Value) -> Option<InsertInfo> {
        let i = f.get("insert")?;
        let of = text(&i["of"]);
        let part = of
            .rsplit_once(':')
            .map_or(of.as_str(), |(_, p)| p)
            .to_owned();
        Some(InsertInfo {
            part,
            project: i["rev"]["project"].as_str().map(str::to_owned),
            dependency: None,
            label: i["rev"]["label"].as_str().map(str::to_owned),
            count: i["count"].as_u64(),
            warnings: f["warnings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| w["code"].as_str().map(str::to_owned))
                .collect(),
            behind: None,
        })
    }

    /// What it inserts, for people: `pcb`, or `fasteners:pcb`.
    pub fn of(&self) -> String {
        match &self.dependency {
            Some(d) => format!("{d}:{}", self.part),
            None => self.part.clone(),
        }
    }

    /// Its pin, for people: `working`, `label B`, `label A obsolete`.
    pub fn rev_text(&self) -> String {
        match &self.label {
            None => "working".to_owned(),
            Some(l) if self.warned("insert_obsolete") => format!("label {l} obsolete"),
            Some(l) => format!("label {l}"),
        }
    }

    /// Whether its rebuild warned `code`.
    pub fn warned(&self, code: &str) -> bool {
        self.warnings.iter().any(|w| w == code)
    }
}

/// A delete_body as its report gives it: the solids it takes out by key
/// (an insert's ID expanded to its keys), and as people name them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeleteInfo {
    pub solids: Vec<String>,
    /// An insert all of whose solids it takes, by the insert's ID; else
    /// each key.
    pub named: Vec<String>,
}

impl DeleteInfo {
    /// `brd/boss`, `brd`, `a, b`, `a, b, c and 2 more`.
    pub fn text(&self) -> String {
        match self.named.as_slice() {
            [] => "nothing".to_owned(),
            [a, b, c, rest @ ..] if !rest.is_empty() => {
                format!("{a}, {b}, {c} and {} more", rest.len())
            }
            all => all.join(", "),
        }
    }
}

/// `keys` as people name them: an insert by its ID where every solid it
/// founds is among them, else each key, each once, in order.
fn named(keys: &[String], features: &[Feature]) -> Vec<String> {
    let mut per: HashMap<&str, u64> = HashMap::new();
    for k in keys {
        if let Some((f, _)) = k.split_once('/') {
            *per.entry(f).or_default() += 1;
        }
    }
    let whole = |f: &str| {
        features
            .iter()
            .find(|x| x.id == f)
            .and_then(|x| x.insert.as_ref())
            .and_then(|i| i.count)
            .is_some_and(|n| per.get(f) == Some(&n))
    };
    let mut out: Vec<String> = Vec::new();
    for k in keys {
        let name = match k.split_once('/') {
            Some((f, _)) if whole(f) => f.to_owned(),
            _ => k.clone(),
        };
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// What an instance places: a part at a revision, whether it is fixed,
/// and what its assembly's mates leave it.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub part: String,
    /// `working`, `label B`, or `label B obsolete` when its record is.
    pub rev: String,
    pub fixed: bool,
    /// Its state in the solve (`well`, `under`, `over`, `failing`) and
    /// its degrees of freedom, when its assembly has mates.
    pub solve: Option<(String, u64)>,
    /// Where it is in its assembly.
    pub pose: Option<Pose>,
    /// Another project's ID, for an instance of a dependency's part.
    pub project: Option<String>,
    /// That project's dependency name (its ID until the window knows it).
    pub dependency: Option<String>,
    /// A newer official label of its part, when there is one.
    pub outdated: Option<String>,
}

/// A mate: its form (`revolute` and so on), its connectors as requests
/// give them, its state in the solve when it built (`well`,
/// `redundant`), both connectors' frames in the assembly as solved, its
/// measured value as the tree says it (`4.0°`, `12.5 mm`), the stop it
/// rests on (`at max`), and its limits.
#[derive(Clone, Debug, PartialEq)]
pub struct MateInfo {
    pub form: String,
    pub a: String,
    pub b: String,
    pub state: Option<String>,
    pub frames: Option<[Pose; 2]>,
    pub value: Option<String>,
    pub stop: Option<String>,
    pub limits: MateLimits,
}

/// A mate's stops, in radians and meters: each value's `(min, max)`,
/// either bound missing for a one-sided stop.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MateLimits {
    pub angle: Option<(Option<f64>, Option<f64>)>,
    pub distance: Option<(Option<f64>, Option<f64>)>,
}

impl MateLimits {
    /// From a report's `mate.limits` (`{angle_rad: {min, max},
    /// distance_m: …}`); none when it has none.
    pub fn from_json(v: &Value) -> MateLimits {
        let range = |r: &Value| {
            r.is_object()
                .then(|| (r["min"].as_f64(), r["max"].as_f64()))
        };
        MateLimits {
            angle: range(&v["angle_rad"]),
            distance: range(&v["distance_m"]),
        }
    }
}

/// The lines a mate's limits draw on its frames (`a`'s frame), `length`
/// being the frames' axis length:
/// - an angle range: an arc of 0.8 `length` in `a`'s xy plane from min
///   to max about `a`'s z (from `a`'s x), and a tick from the origin
///   out to each bound;
/// - a distance range: a bar along `a`'s z from min to max, and a tick
///   across (along `a`'s x, a tenth of `length` each way) at each bound.
///
/// One-sided ranges draw their tick alone. Each line is a polyline.
pub fn limit_lines(frames: &[Pose; 2], limits: &MateLimits, length: f64) -> Vec<Vec<[f64; 3]>> {
    let a = &frames[0];
    let at = |p: [f64; 3], v: [f64; 3], s: f64| [0, 1, 2].map(|k| p[k] + v[k] * s);
    let mut out = Vec::new();
    if let Some((min, max)) = limits.angle {
        let r = 0.8 * length;
        if let (Some(lo), Some(hi)) = (min, max) {
            out.push(ryucad::mate::arc(a.origin, a.x, a.y, r, lo, hi, 32));
        }
        for b in [min, max].into_iter().flatten() {
            let end = ryucad::mate::arc(a.origin, a.x, a.y, r, b, b, 1)[0];
            out.push(vec![a.origin, end]);
        }
    }
    if let Some((min, max)) = limits.distance {
        if let (Some(lo), Some(hi)) = (min, max) {
            out.push(vec![at(a.origin, a.z, lo), at(a.origin, a.z, hi)]);
        }
        for b in [min, max].into_iter().flatten() {
            let c = at(a.origin, a.z, b);
            out.push(vec![at(c, a.x, -0.1 * length), at(c, a.x, 0.1 * length)]);
        }
    }
    out
}

impl MateInfo {
    /// The tree's words for a report's `value`: the angle to a tenth of a
    /// degree, the distance to a thousandth of its unit, trailing zeros
    /// dropped; `None` when it has neither.
    pub fn value_text(v: &Value) -> Option<String> {
        let mut out = Vec::new();
        if let Some(a) = v["angle_deg"].as_f64() {
            out.push(format!("{a:.1}°"));
        }
        if let Some(d) = v["distance"].as_str() {
            let (n, unit) = d.split_once(' ').unwrap_or((d, ""));
            match n.parse::<f64>() {
                Ok(x) => {
                    let s = format!("{x:.3}");
                    let s = s.trim_end_matches('0').trim_end_matches('.');
                    out.push(format!("{s} {unit}").trim_end().to_owned());
                }
                Err(_) => out.push(d.to_owned()),
            }
        }
        (!out.is_empty()).then(|| out.join(", "))
    }

    /// The tree's words for a report's `limit`: `at max` with one stop,
    /// `angle at max, distance at min` with two; `None` when free.
    pub fn stop_text(v: &Value) -> Option<String> {
        let stops: Vec<(&str, &str)> = ["angle", "distance"]
            .into_iter()
            .filter_map(|k| Some((k, v[k].as_str()?)))
            .collect();
        match stops.as_slice() {
            [] => None,
            [(_, s)] => Some(format!("at {s}")),
            many => Some(
                many.iter()
                    .map(|(k, s)| format!("{k} at {s}"))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
        }
    }

    /// The instance path a connector is on: `base`, `ring:2/pin`. The
    /// connector is `<assembly>/<path>[/<solid>/<name>]`.
    pub fn path_of(connector: &str) -> String {
        let segments: Vec<&str> = connector.split('/').skip(1).collect();
        let entity = segments
            .last()
            .is_some_and(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit()));
        let keep = if entity {
            segments.len().saturating_sub(2)
        } else {
            segments.len()
        };
        segments[..keep].join("/")
    }

    /// The body key and face name a connector on a face names:
    /// `(<path>/<solid>, <name>)`; `None` for an occurrence's own frame.
    pub fn face_of(connector: &str) -> Option<(String, String)> {
        let segments: Vec<&str> = connector.split('/').skip(1).collect();
        let (name, rest) = segments.split_last()?;
        let entity = name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit());
        (entity && rest.len() >= 2).then(|| (rest.join("/"), (*name).to_owned()))
    }
}

/// An assembly's solve, in brief: its state, its freedom, whether it
/// holds and whether its stored poses are stale.
#[derive(Clone, Debug, PartialEq)]
pub struct Solve {
    pub state: String,
    pub dof: u64,
    pub converged: bool,
    pub stale: bool,
}

/// A rigid placement: where a part's origin and axes sit in the model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub z: [f64; 3],
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        origin: [0.0; 3],
        x: [1.0, 0.0, 0.0],
        y: [0.0, 1.0, 0.0],
        z: [0.0, 0.0, 1.0],
    };

    /// A pose as the daemon writes one.
    pub fn from_json(v: &Value) -> Pose {
        Pose::of(triple(&v["origin_m"]), triple(&v["z"]), triple(&v["x"]))
    }

    /// The pose with its origin at `origin`, its z along `z` and its x
    /// along `x` made perpendicular to it, as the daemon builds poses.
    pub fn of(origin: [f64; 3], z: [f64; 3], x: [f64; 3]) -> Pose {
        let unit = |a: [f64; 3]| {
            let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
            [a[0] / n, a[1] / n, a[2] / n]
        };
        let z = unit(z);
        let d = x[0] * z[0] + x[1] * z[1] + x[2] * z[2];
        let x = unit([x[0] - d * z[0], x[1] - d * z[1], x[2] - d * z[2]]);
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        Pose { origin, x, y, z }
    }

    /// Whether both are one placement, as two of the daemon's answers give
    /// it: one may write the axes as they are stored and another made unit,
    /// so [`Pose::of`] rounds them differently (#2541).
    pub fn is_at(&self, other: &Pose) -> bool {
        const NEAR: f64 = 1e-9;
        [
            (self.origin, other.origin),
            (self.x, other.x),
            (self.z, other.z),
        ]
        .iter()
        .all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() <= NEAR))
    }

    /// A direction in the part's frame, in the model's.
    pub fn turn(&self, v: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|k| self.x[k] * v[0] + self.y[k] * v[1] + self.z[k] * v[2])
    }

    /// A point in the part's frame, in the model's.
    pub fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        let t = self.turn(p);
        [0, 1, 2].map(|k| t[k] + self.origin[k])
    }

    /// The ends of its x, y and z axes drawn `length` long from its
    /// origin.
    pub fn axes(&self, length: f64) -> [[f64; 3]; 3] {
        [self.x, self.y, self.z].map(|a| [0, 1, 2].map(|k| self.origin[k] + a[k] * length))
    }

    /// A direction in the model's frame, in the part's.
    pub fn unturn(&self, v: [f64; 3]) -> [f64; 3] {
        let dot = |a: [f64; 3]| a[0] * v[0] + a[1] * v[1] + a[2] * v[2];
        [dot(self.x), dot(self.y), dot(self.z)]
    }

    /// A point in the model's frame, in the part's.
    pub fn unapply(&self, p: [f64; 3]) -> [f64; 3] {
        self.unturn([0, 1, 2].map(|k| p[k] - self.origin[k]))
    }
}

/// An occurrence of an assembly: its instance path, its part, its solids
/// by founder with their body hashes, and its pose.
#[derive(Clone, Debug, PartialEq)]
pub struct Occurrence {
    pub path: String,
    pub part: String,
    /// Another project's ID, for a dependency's part.
    pub project: Option<String>,
    pub solids: Vec<(String, String)>,
    /// Those of its solids that are sheets (ryucad 18), by founder.
    pub sheets: Vec<String>,
    pub origin: [f64; 3],
    pub z: [f64; 3],
    pub x: [f64; 3],
}

/// How a sketch solved: `under`, `well` or `over`, the freedom left, and
/// whether its stored positions are stale.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchState {
    pub state: String,
    pub dof: u64,
    pub stale: bool,
}

/// A solid as the model shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    /// Its founder.
    pub id: String,
    /// Its chain, founder first.
    pub features: Vec<String>,
    /// The hash of its body as shown, when anything of it built.
    pub hash: Option<String>,
    /// Why its last feature failed: it shows as the last that built.
    pub error: Option<Value>,
    /// Whether its body is a sheet (ryucad 18): drawn two-sided, never
    /// capped, its back faces picked.
    pub sheet: bool,
    /// A sheet's boundaries (rings of laminar edges; none: closed), when
    /// its report says; an occurrence's sheet doesn't.
    pub boundaries: Option<u64>,
    /// A reference import's body, here or in an insert's source.
    pub reference: bool,
    /// Which tint its cut faces take: its part's
    /// (`ryucad::render::cut_tint`), an occurrence's the part it places.
    pub tint: u8,
}

impl Solid {
    /// How the tree says it failed, if it did: `failed (code)`, and
    /// `showing its last good state` only when a feature of its chain
    /// built, so there is a state to show (issue #213).
    pub fn failure(&self) -> Option<String> {
        let code = self.error.as_ref()?["code"].as_str()?;
        Some(match self.hash {
            Some(_) => format!("failed ({code}), showing its last good state"),
            None => format!("failed ({code})"),
        })
    }
}

/// A part: its features in order, and its solids.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub id: String,
    pub revision: String,
    pub features: Vec<Feature>,
    /// The solids of the model, not consumed, in list order.
    pub solids: Vec<Solid>,
    /// Why the part's list can't be read.
    pub error: Option<Value>,
    /// Whether it is an assembly.
    pub assembly: bool,
    /// An assembly's occurrences.
    pub occurrences: Vec<Occurrence>,
    /// An assembly's solve, when it has mates or instance patterns.
    pub solve: Option<Solve>,
    /// Each solid's place in `solids`, by ID: an assembly of 100,000
    /// occurrences has as many solids (empty: looked for in order).
    pub by_id: HashMap<String, usize>,
    /// Each occurrence's place in `occurrences`, by path (empty: looked
    /// for in order).
    pub by_path: HashMap<String, usize>,
}

/// Three numbers from JSON.
fn triple(v: &Value) -> [f64; 3] {
    let x = |i: usize| v[i].as_f64().unwrap_or_default();
    [x(0), x(1), x(2)]
}

impl Occurrence {
    pub fn from_json(v: &Value) -> Occurrence {
        Occurrence {
            path: text(&v["path"]),
            part: text(&v["part"]),
            project: v["rev"]["project"].as_str().map(str::to_owned),
            solids: v["solids"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| (text(&s["solid"]), text(&s["hash"])))
                .collect(),
            sheets: v["solids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["kind"] == "sheet")
                .map(|s| text(&s["solid"]))
                .collect(),
            origin: triple(&v["pose"]["origin_m"]),
            z: triple(&v["pose"]["z"]),
            x: triple(&v["pose"]["x"]),
        }
    }

    /// Where it is.
    pub fn pose(&self) -> Pose {
        Pose::of(self.origin, self.z, self.x)
    }
}

impl Part {
    /// A part from a rebuild report (`rebuild` or `model.changed`).
    pub fn from_report(v: &Value) -> Part {
        let mut features: Vec<Feature> = v["features"]
            .as_array()
            .map(|fs| {
                fs.iter()
                    .map(|f| Feature {
                        id: text(&f["id"]),
                        ty: f["type"].as_str().map(str::to_owned),
                        hash: f["hash"].as_str().map(str::to_owned),
                        sketch: f.get("sketch").map(|s| SketchState {
                            state: text(&s["state"]),
                            dof: s["dof"].as_u64().unwrap_or_default(),
                            stale: s["stale"] == true,
                        }),
                        uses: texts(&f["uses"]),
                        operation: f["operation"].as_str().map(str::to_owned),
                        solids: texts(&f["solids"]),
                        consumes: texts(&f["consumes"]),
                        error: (f["ok"] == false).then(|| f["error"].clone()),
                        instance: f.get("instance").map(|i| Placed {
                            part: text(&i["part"]),
                            rev: match i["rev"]["label"].as_str() {
                                Some(l) if i["pin"]["obsolete"] == true => {
                                    format!("label {l} obsolete")
                                }
                                Some(l) => format!("label {l}"),
                                None => text(&i["rev"]),
                            },
                            fixed: i["fixed"] == true,
                            solve: i.get("solve").map(|s| {
                                (text(&s["state"]), s["dof"].as_u64().unwrap_or_default())
                            }),
                            pose: i.get("pose").map(Pose::from_json),
                            project: i["rev"]["project"].as_str().map(str::to_owned),
                            dependency: i["rev"]["project"].as_str().map(str::to_owned),
                            outdated: None,
                        }),
                        mate: f.get("mate").map(|m| MateInfo {
                            form: text(&m["form"]),
                            a: text(&m["a"]),
                            b: text(&m["b"]),
                            state: m["state"].as_str().map(str::to_owned),
                            frames: m.get("frames").map(|f| {
                                let pose = |p: &Value| {
                                    Pose::of(
                                        triple(&p["origin_m"]),
                                        triple(&p["z"]),
                                        triple(&p["x"]),
                                    )
                                };
                                [pose(&f["a"]), pose(&f["b"])]
                            }),
                            value: MateInfo::value_text(&m["value"]),
                            stop: MateInfo::stop_text(&m["limit"]),
                            limits: MateLimits::from_json(&m["limits"]),
                        }),
                        copies: f["copies"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|c| format!("{}/{}", text(&c["copy"]), text(&c["seed"])))
                            .collect(),
                        import: f.get("import").map(ImportInfo::from_json),
                        form: f["form"].as_str().map(str::to_owned),
                        driver: f["driver"].as_str().map(str::to_owned),
                        datum: f
                            .get("datum")
                            .and_then(ryucad::render::DatumShape::from_report),
                        body: crate::core::bodies::BodyInfo::from_report(f),
                        sheet: crate::core::sheet::SheetInfo::from_report(f),
                        tweak: crate::core::tweaks::TweakInfo::from_report(f),
                        insert: InsertInfo::from_report(f),
                        delete: f.get("delete_body").map(|d| DeleteInfo {
                            solids: texts(&d["solids"]),
                            named: Vec::new(),
                        }),
                        spec: f["spec"]
                            .as_str()
                            .map(str::to_owned)
                            .or_else(|| cosmetic_label(f)),
                    })
                    .collect()
            })
            .unwrap_or_default();
        // A delete's names read the inserts listed with it.
        let names: Vec<Option<Vec<String>>> = features
            .iter()
            .map(|f| f.delete.as_ref().map(|d| named(&d.solids, &features)))
            .collect();
        for (f, n) in features.iter_mut().zip(names) {
            if let (Some(d), Some(n)) = (f.delete.as_mut(), n) {
                d.named = n;
            }
        }
        let tint = ryucad::render::cut_tint(v["part"].as_str().unwrap_or_default());
        let solids: Vec<Solid> = v["solids"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| Solid {
                id: text(&s["solid"]),
                features: texts(&s["features"]),
                hash: s["hash"].as_str().map(str::to_owned),
                error: (s["ok"] == false).then(|| s["error"].clone()),
                // A reference import's body is a sheet, but it is drawn,
                // picked and listed as the file has it (ryucad 21.C).
                sheet: s["kind"] == "sheet" && s["reference"] != true,
                boundaries: s["boundaries"].as_u64(),
                reference: s["reference"] == true,
                tint,
            })
            .collect();
        let assembly = v["kind"] == "assembly";
        let occurrences: Vec<Occurrence> = v["occurrences"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Occurrence::from_json)
            .collect();
        // An assembly's solids are its occurrences': each under the
        // instance that places it, by its body's hash.
        let solids = match assembly {
            false => solids,
            true => occurrences
                .iter()
                .flat_map(|o| {
                    // A copy is under the pattern that places it.
                    let top = o
                        .path
                        .split(['/', ':'])
                        .next()
                        .unwrap_or_default()
                        .to_owned();
                    let tint = ryucad::render::cut_tint(&o.part);
                    o.solids.iter().map(move |(s, h)| Solid {
                        id: format!("{}/{s}", o.path),
                        features: vec![top.clone()],
                        hash: Some(h.clone()),
                        error: None,
                        sheet: o.sheets.contains(s),
                        boundaries: None,
                        reference: false,
                        tint,
                    })
                })
                .collect(),
        };
        let by_id = solids
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.clone(), i))
            .collect();
        let by_path = occurrences
            .iter()
            .enumerate()
            .map(|(i, o)| (o.path.clone(), i))
            .collect();
        Part {
            id: text(&v["part"]),
            revision: text(&v["revision"]),
            features,
            solids,
            by_id,
            by_path,
            error: v.get("error").cloned(),
            assembly,
            occurrences,
            solve: v.get("solve").map(|s| Solve {
                state: text(&s["state"]),
                dof: s["dof"].as_u64().unwrap_or_default(),
                converged: s["converged"] == true,
                stale: s["stale"] == true,
            }),
        }
    }

    /// The occurrence a solid key (`<path>/<solid>`) of an assembly names,
    /// with the solid.
    pub fn occurrence(&self, key: &str) -> Option<(&Occurrence, &str)> {
        let (o, solid) = self.split_key(key)?;
        let (_, hash) = o.solids.iter().find(|(s, _)| s == solid)?;
        Some((o, hash))
    }

    /// An assembly's solid key (`<path>/<solid>`) split into the
    /// occurrence it names and its solid. A solid's key may hold `/` (an
    /// inserted solid's is `<insert>/<source key>`, nested inserts' more:
    /// #1661), so the split is where an occurrence's path ends and one of
    /// its solids follows, never simply at the last `/`.
    pub fn split_key<'k>(&self, key: &'k str) -> Option<(&Occurrence, &'k str)> {
        let find = |path: &str| match self.by_path.is_empty() {
            true => self.occurrences.iter().find(|o| o.path == path),
            false => self.by_path.get(path).map(|i| &self.occurrences[*i]),
        };
        let mut first = None;
        for (i, _) in key.match_indices('/') {
            let (path, solid) = (&key[..i], &key[i + 1..]);
            let Some(o) = find(path) else { continue };
            if o.solids.iter().any(|(s, _)| s == solid) {
                return Some((o, solid));
            }
            first.get_or_insert((o, solid));
        }
        first
    }

    /// The occurrence path of an assembly's solid key (`<path>/<solid>`),
    /// split as [`Part::split_key`] does; at its last `/` when no
    /// occurrence the part knows matches.
    pub fn path_of<'k>(&self, key: &'k str) -> Option<&'k str> {
        match self.split_key(key) {
            Some((_, solid)) => Some(&key[..key.len() - solid.len() - 1]),
            None => key.rsplit_once('/').map(|(p, _)| p),
        }
    }

    pub fn feature(&self, id: &str) -> Option<&Feature> {
        self.features.iter().find(|f| f.id == id)
    }

    /// The solid founded by `id`, if the model shows it.
    pub fn solid(&self, id: &str) -> Option<&Solid> {
        match self.by_id.is_empty() {
            true => self.solids.iter().find(|s| s.id == id),
            false => self.by_id.get(id).map(|i| &self.solids[*i]),
        }
    }

    /// The solids the model shows that insert `id` founds, in order.
    pub fn inserted(&self, id: &str) -> Vec<&Solid> {
        let prefix = format!("{id}/");
        self.solids
            .iter()
            .filter(|s| s.id.starts_with(&prefix))
            .collect()
    }

    /// The features that found solids, in list order: what a feature can
    /// act on, consumed ones included (the daemon says which can't).
    pub fn founders(&self) -> Vec<String> {
        self.features
            .iter()
            .filter(|f| f.founds())
            .map(|f| f.id.clone())
            .collect()
    }

    /// Whether solid `id` is a reference import's (design 364): its
    /// founder is an import in reference mode, built or not.
    pub fn is_reference(&self, id: &str) -> bool {
        self.feature(id)
            .and_then(|f| f.import.as_ref())
            .is_some_and(|i| i.reference)
    }

    /// The solids a feature may act on: the founders, less reference
    /// imports', which nothing changes (`reference_body`).
    pub fn modellable(&self) -> Vec<String> {
        self.founders()
            .into_iter()
            .filter(|s| !self.is_reference(s))
            .collect()
    }

    /// The solids the model shows that `feature` founds or acts on.
    pub fn solids_of(&self, feature: &str) -> Vec<&Solid> {
        self.solids
            .iter()
            .filter(|s| s.features.iter().any(|f| f == feature))
            .collect()
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(text).collect()
}

/// A body's place: its part and the feature that names it: a solid's
/// founder, or a sketch.
pub type BodyKey = (String, String);

/// A part as `part.list` lists it: what the tree says of a part whose
/// report the window hasn't loaded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub assembly: bool,
    pub features: usize,
    pub revision: String,
    /// How many of its features failed, when the daemon has built it.
    pub failed: Option<u64>,
    /// Why its list can't be read.
    pub error: Option<Value>,
}

impl Listed {
    pub fn from_json(v: &Value) -> Listed {
        Listed {
            assembly: v["kind"] == "assembly",
            features: v["features"].as_u64().unwrap_or(0) as usize,
            revision: v["revision"].as_str().unwrap_or_default().to_owned(),
            failed: v["failed"].as_u64(),
            error: v.get("error").cloned(),
        }
    }
}

/// How long after each failure a body's mesh is asked for again, when the
/// failure may pass; after the last, the failure is said.
pub const MESH_RETRIES: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(5)];

/// The model as the window knows it.
#[derive(Debug, Default)]
pub struct Model {
    pub default_unit: String,
    /// The parts whose reports the window has loaded.
    pub parts: BTreeMap<String, Part>,
    /// Every part the daemon lists, loaded or not.
    pub listed: BTreeMap<String, Listed>,
    /// The parts each part places or inserts, and how many of each, as
    /// `part.uses` last had them (#2403): `None` until it answers, and
    /// with an older daemon.
    pub placing: Option<BTreeMap<String, BTreeMap<String, u64>>>,
    /// Who uses what, from `listed` and `placing`, made again
    /// ([`Model::follow_uses`]) when what it is made from moved.
    pub uses: crate::core::route::Uses,
    pub(crate) uses_moved: bool,
    /// The keys that show each body, by its hash: where a mesh fetched
    /// once goes, for every occurrence of it.
    showing: HashMap<String, BTreeSet<BodyKey>>,
    /// What the window shows when it isn't told, as the daemon has it:
    /// the project's one root assembly, else every part that isn't one.
    pub model_parts: Vec<String>,
    /// Display meshes by part and solid, each for the body hash it says,
    /// in its part's frame: occurrences of one body share one. Each is at
    /// the level it was fetched at ([`Model::fetch_level`]).
    pub meshes: BTreeMap<BodyKey, Arc<WireBody>>,
    /// How many faces the mesh of a body (by its hash) left out, for those
    /// that did: read every frame, so never counted over `meshes`.
    unmeshed: BTreeMap<String, usize>,
    /// Meshes asked for and not yet answered, by the body hash they were
    /// asked for at: a burst of changes asks for each body once.
    pub asked: BTreeMap<BodyKey, String>,
    /// Bodies whose mesh failed in a way that may pass: how often it was
    /// tried again, and when it is due next ([`Model::retry_mesh`]).
    pub(crate) mesh_retries: BTreeMap<BodyKey, (usize, Option<Instant>)>,
    /// The bodies a cancel left out, by hash and each part that showed
    /// them then: no report asks for them, until the person does, they
    /// change, or a mesh comes for another part (#2574).
    pub(crate) left_out: BTreeMap<String, BTreeSet<String>>,
    /// The daemon went with requests unanswered: the next part list has
    /// every loaded part ask for what it lacks (#2281).
    pub(crate) lost_answers: bool,
    /// The user's display quality: the level `meshes` are fetched at,
    /// but in a large view.
    pub base: Quality,
    /// Bodies' meshes at the other levels of detail, by body hash and
    /// level (see [`crate::core::lod`]).
    pub levels: BTreeMap<(String, Quality), Arc<WireBody>>,
    /// Levels asked for and not yet answered.
    pub levels_asked: std::collections::BTreeSet<(String, Quality)>,
    /// How sketches are drawn, by part and feature, each for the part
    /// revision it says.
    pub sketches: BTreeMap<BodyKey, Arc<Drawing>>,
    /// Sketches asked for and not yet answered, by the part revision they
    /// were asked for at.
    pub sketches_asked: BTreeMap<BodyKey, String>,
    /// How paths and helices are drawn, by part and feature, each for the
    /// part revision it says ([`crate::core::datums`]).
    pub paths: BTreeMap<BodyKey, Arc<crate::core::datums::PathDrawing>>,
    /// Paths asked for and not yet answered, by the part revision.
    pub paths_asked: BTreeMap<BodyKey, String>,
    /// Each shown part's holes (`holes.list`), by part, each for the part
    /// revision it says ([`crate::core::threads`]).
    pub holes: BTreeMap<String, Arc<crate::core::threads::HoleTable>>,
    /// Holes asked for and not yet answered, by the part revision.
    pub holes_asked: BTreeMap<String, String>,
    /// Parts whose holes were wanted at a newer revision while an ask was
    /// on its way: asked again once it comes (#849).
    pub holes_again: BTreeSet<String>,
    /// The part or assembly the window shows, as its participant's focus
    /// says; `None` for the project's model.
    pub focus: Option<String>,
    /// What was opened and hasn't loaded yet (#2403): what was open stays
    /// drawn and named until its report comes, so that the picture is
    /// never of one thing and the name of another.
    pub opening: Option<String>,
    /// The open part that left the project, until something is opened: the
    /// project's model shows in its place.
    pub gone: Option<String>,
    /// Instances being dragged, by assembly and instance: where the last
    /// `assembly.solve` put them, drawn there until the move is written
    /// and the assembly's next report says where they are.
    pub preview: BTreeMap<(String, String), Pose>,
    /// What the window hides, as its participant's hidden set says:
    /// occurrences (`<asm>/<path>`) and solids (`<part>/<solid>`).
    pub hidden: std::collections::BTreeSet<String>,
    /// Whether the window is in X-ray, and what it draws see-through by
    /// hand (named as `hidden` is), as its participant says: what is glass
    /// is [`crate::core::glass::Glass`]. Neither moves
    /// [`Model::generation`]: the same meshes are drawn.
    pub xray: bool,
    pub see_through: std::collections::BTreeSet<String>,
    /// Where the explode drawn moves an assembly's occurrences: its
    /// assembly, and each moved occurrence's offset by path, applied
    /// after its pose ([`Model::pose`]).
    pub exploded: Option<(String, BTreeMap<String, ryucad::explode::Offset>)>,
    /// How each drawn body's faces look, by key, as the daemon says with
    /// what the Appearance window drags laid over it; a body with none is
    /// drawn plain.
    pub looks: Arc<BTreeMap<BodyKey, Arc<crate::core::appearance::Look>>>,
    /// The flat view's body (design 346, The app): a sheet metal solid's
    /// flat, drawn and picked in place of its folded mesh at every level
    /// while the view is on. Its names are the folded body's, so a pick
    /// on it is the same reference.
    pub flat: Option<(BodyKey, Arc<WireBody>)>,
    /// Bumped whenever anything here changes, so views know to redraw.
    pub generation: u64,
    /// How many of its bumps were meshes the tree's rows say nothing of
    /// ([`Model::tree_rev`]).
    quiet: u64,
    /// The latest bumps in a row that were only bodies' meshes coming
    /// ([`Model::take_mesh`]), oldest first: each generation, and the keys
    /// that show the body ([`Model::arrived`]).
    arrivals: Vec<(u64, Vec<BodyKey>)>,
    /// The latest generation [`Model::arrived`] was asked from: what came
    /// by then has been taken, and goes when the next mesh comes.
    taken: AtomicU64,
    /// Bumped whenever only where occurrences sit changed (an explode, a
    /// playing motion): the picker follows it, the tree doesn't (#1515).
    pub poses: u64,
    /// The body hashes whose mesh at the display quality came since the
    /// generation last moved, in order: picking indexes faces in that
    /// mesh, so a picker takes them in place ([`crate::core::pick::Picker::refresh`])
    /// rather than being made again over every occurrence (#237).
    pub reindexed: Vec<String>,
    /// Dependencies' names and outdated instances, which every loaded
    /// instance is marked with.
    pub marks: crate::core::deps::Marks,
    /// [`Model::held_bytes`], and the generation and number of levels it
    /// was worked out at.
    held: std::sync::Mutex<Option<((u64, usize), u64)>>,
    /// Parts whose reports are asked for and not yet answered.
    pub loading: BTreeSet<String>,
    /// Parts a notification named while their reports were on their
    /// way: asked again once each comes (#849).
    pub again: BTreeSet<String>,
    /// The revision each part in `loading` was last asked for at.
    pub(crate) asked_at: BTreeMap<String, Option<String>>,
    /// Parts the tree, as it draws, found it wants loaded (its rows
    /// opened): loaded once it is drawn ([`Workspace::load_wanted`]).
    pub wanted: std::sync::Mutex<BTreeSet<String>>,
    /// The faces the feature chosen in the tree made, by the solid that
    /// shows them; and the feature, once asked for.
    pub made: Option<Made>,
    pub(crate) made_for: Option<BodyKey>,
    /// The chosen delete's ghosts, as they come.
    pub deleted: Option<crate::core::inserts::Deleted>,
    /// The sweep or loft chosen in the tree as `sweep.get` drew it: its
    /// profile and path, or its sections with their starts.
    pub swept: Option<crate::core::sweeps::SweepDrawing>,
    /// The part revision the chosen feature was last looked at for a
    /// sweep's or loft's drawing.
    pub(crate) swept_at: Option<String>,
    /// Sheet metal solids' tables and flats, as read (design 346, The
    /// app): the Part tile's sheet metal section and what a chosen unfold
    /// or refold paints.
    pub sheets: crate::core::sheet::Cache,
    /// The flat view (View > Flat pattern), while on.
    pub flat_view: Option<crate::core::flat::FlatView>,
    /// What a tile lights up in the scene, each reference in its colour
    /// (sRGB), over the selection: instances (`<asm>/<path>`, all they
    /// place), faces, edges or vertices. The row under a panel's pointer
    /// sets it ([`crate::core::hover`]), which clears it, and hands the same list back while nothing changes: it is then
    /// neither copied nor worked out again. Setting it doesn't move
    /// [`Model::generation`].
    pub lit: Arc<Vec<(String, [f32; 3])>>,
    /// How many meshes were fetched: an unchanged body is never fetched
    /// twice.
    pub fetched: u64,
    /// How many `mesh.get`s the workspace's `fetch` sent: a part's bodies
    /// go by the batch, as an assembly's do (#801).
    pub mesh_requests: u64,
    /// How many requests [`crate::core::workspace::Workspace::fetch_levels`]
    /// has sent: a part's bodies at one level go by the batch (#876).
    pub level_requests: u64,
    /// How many bytes answers brought after their lines: meshes, mostly.
    pub received: u64,
    /// What the model was last read at: its revision and the draft's
    /// suggestions laid.
    pub(crate) drawn: (Option<String>, Vec<String>),
}

/// What [`Model::open`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// It was open already.
    Already,
    /// It isn't loaded: ask for it, and open it again once it is.
    Waits,
    Now,
}

/// What the window calls the project's model: every part a project with no
/// single root assembly shows.
pub const WHOLE_PROJECT: &str = "Whole project";

impl Model {
    /// The project's default unit, as forms show it (millimetres when
    /// it doesn't parse).
    pub fn unit(&self) -> ryucad::units::Unit {
        ryucad::units::Unit::parse(&self.default_unit).unwrap_or(ryucad::units::Unit::Mm)
    }

    /// The part a tree row's reference shows (#541): a part's own
    /// (`bracket`, loaded or only listed), or the part an instance places
    /// (`frame/b1`) when it is this project's.
    pub fn part_of_row(&self, reference: &str) -> Option<String> {
        match reference.split_once('/') {
            None => (self.parts.contains_key(reference) || self.listed.contains_key(reference))
                .then(|| reference.to_owned()),
            Some((asm, inst)) => {
                let placed = self.parts.get(asm)?.feature(inst)?.instance.as_ref()?;
                placed.project.is_none().then(|| placed.part.clone())
            }
        }
    }

    /// The part that opening the body `key` opens: the one its occurrence
    /// places when it is this project's, or a part's own unless it is
    /// already all the window shows.
    pub fn opens(&self, key: &BodyKey) -> Option<String> {
        let p = self.parts.get(&key.0)?;
        if p.assembly {
            let (o, _) = p.split_key(&key.1)?;
            return o.project.is_none().then(|| o.part.clone());
        }
        (self.shown() != [key.0.as_str()]).then(|| key.0.clone())
    }

    /// Takes a part's report. Returns the bodies whose meshes are now
    /// missing or stale: they need fetching ([`Model::sketches_wanted`]
    /// says the same of sketches).
    pub fn apply_part(&mut self, report: &Value) -> Vec<BodyKey> {
        let mut part = Part::from_report(report);
        Self::mark(&self.marks, &mut part);
        let id = part.id.clone();
        // Back in the project (an undo), it shows again.
        self.gone.take_if(|g| *g == id);
        // The report says where everything is now.
        let dragged = self.preview.len();
        self.preview.retain(|(a, _), _| *a != id);
        // The report the window has already: the daemon tells of an
        // agent's edits a little after they are made, and the window may
        // have read them meanwhile. Nothing worked out from the model is
        // worked out again (#2556); only what it lacks is asked for.
        if dragged == self.preview.len() && self.parts.get(&id) == Some(&part) {
            return (part.solids.iter())
                .filter(|s| s.hash.is_some())
                .map(|s| (id.clone(), s.id.clone()))
                .filter(|k| !self.meshes.contains_key(k))
                .collect();
        }
        // Meshes of solids that are gone, or changed, go, and other levels
        // of bodies nothing shows any more.
        self.meshes.retain(|(p, s), m| {
            *p != id
                || part
                    .solid(s)
                    .is_some_and(|s| s.hash.as_deref() == Some(&m.hash))
        });
        let kept: std::collections::BTreeSet<&String> =
            self.meshes.values().map(|m| &m.hash).collect();
        self.levels.retain(|(h, _), _| kept.contains(h));
        // Drawings of sketches that are gone, or failed, go; the others
        // stay drawn until their new drawing comes.
        self.sketches
            .retain(|(p, f), _| *p != id || part.feature(f).is_some_and(|f| f.sketch.is_some()));
        self.paths
            .retain(|(p, f), _| *p != id || part.feature(f).is_some_and(Feature::is_path));
        let wanted = part
            .solids
            .iter()
            .filter(|s| s.hash.is_some())
            .map(|s| (id.clone(), s.id.clone()))
            .filter(|k| !self.meshes.contains_key(k))
            .collect();
        self.unshow(&id);
        for s in &part.solids {
            if let Some(h) = &s.hash {
                let key = (id.clone(), s.id.clone());
                self.showing.entry(h.clone()).or_default().insert(key);
            }
        }
        let holds = |h: &String| part.solids.iter().any(|s| s.hash.as_ref() == Some(h));
        self.left_out.retain(|h, parts| {
            if parts.contains(&id) && !holds(h) {
                parts.remove(&id);
            }
            !parts.is_empty()
        });
        self.parts.insert(id, part);
        self.generation += 1;
        wanted
    }

    /// Marks every loaded instance with its dependency's name and any
    /// newer label, now and in every report after. They are read again
    /// after every change, and seldom differ: the same marks change
    /// nothing (#2556).
    pub fn set_marks(&mut self, marks: crate::core::deps::Marks) {
        if self.marks == marks {
            return;
        }
        self.marks = marks;
        for part in self.parts.values_mut() {
            Self::mark(&self.marks, part);
        }
        self.generation += 1;
    }

    fn mark(marks: &crate::core::deps::Marks, part: &mut Part) {
        let id = part.id.clone();
        for f in &mut part.features {
            if let Some(i) = f.instance.as_mut() {
                i.dependency = i.project.as_deref().map(|p| marks.name(p));
                i.outdated = marks.outdated(&id, &f.id).map(str::to_owned);
            }
            if let Some(i) = f.insert.as_mut() {
                i.dependency = i.project.as_deref().map(|p| marks.name(p));
            }
        }
    }

    /// Where `feature` of `part` comes from, for people: its type
    /// (`box`); for an assembly's solid (`<path>/<solid>`), the part its
    /// occurrence places and its founder's type there (`plate, box`).
    /// Empty when the window doesn't know.
    pub fn source(&self, part: &str, feature: &str) -> String {
        let Some(p) = self.parts.get(part) else {
            return String::new();
        };
        let ty = |p: &Part, f: &str| p.feature(f).and_then(|f| f.ty.clone());
        if !p.assembly {
            return ty(p, feature).unwrap_or_default();
        }
        let Some((o, _)) = p.occurrence(feature) else {
            return String::new();
        };
        let solid = p.split_key(feature).map_or(feature, |(_, s)| s);
        match self.parts.get(&o.part).and_then(|q| ty(q, solid)) {
            Some(t) => format!("{}, {t}", o.part),
            None => o.part.clone(),
        }
    }

    /// Forgets which bodies `part`'s keys showed.
    fn unshow(&mut self, part: &str) {
        let Some(p) = self.parts.get(part) else {
            return;
        };
        for s in &p.solids {
            if let Some(h) = &s.hash
                && let Some(keys) = self.showing.get_mut(h)
            {
                keys.remove(&(p.id.clone(), s.id.clone()));
                if keys.is_empty() {
                    self.showing.remove(h);
                }
            }
        }
    }

    /// The body hash `key` shows now.
    fn hash_of(&self, key: &BodyKey) -> Option<String> {
        self.parts
            .get(&key.0)
            .and_then(|p| p.solid(&key.1))
            .and_then(|s| s.hash.clone())
    }

    /// The bodies of `keys` to fetch, with their hashes, now noted as
    /// asked for: each body once, however many keys show it. A key whose
    /// body is already here (another occurrence of it) takes that mesh,
    /// and one whose body is asked for under another key waits for it.
    pub fn ask(&mut self, keys: Vec<BodyKey>) -> Vec<(BodyKey, String)> {
        // Indexed once per call: an assembly asks for 100,000 keys at once.
        let mut here: HashMap<String, Arc<WireBody>> = self
            .meshes
            .values()
            .map(|m| (m.hash.clone(), Arc::clone(m)))
            .collect();
        let mut asked: std::collections::HashSet<String> = self.asked.values().cloned().collect();
        let mut out = Vec::new();
        for key in keys {
            let Some(hash) = self.hash_of(&key) else {
                continue;
            };
            if let Some(m) = here.get(&hash).cloned() {
                self.left_out.remove(&hash);
                self.meshes.insert(key, m);
                self.generation += 1;
                continue;
            }
            if self.left_out.get(&hash).is_some_and(|p| p.contains(&key.0)) {
                continue;
            }
            if asked.insert(hash.clone()) {
                self.asked.insert(key.clone(), hash.clone());
                out.push((key, hash));
            }
        }
        here.clear();
        out
    }

    /// An answer to asking for `key` at `hash` came, or will never come.
    /// Whatever it brought, later reports ask again if they need to.
    pub fn answered(&mut self, key: &BodyKey, hash: &str) {
        if self.asked.get(key).is_some_and(|h| h == hash) {
            self.asked.remove(key);
        }
    }

    /// Meshing the bodies hashed so was cancelled: they are left out of
    /// every part that shows them now, as one mesh serves them all.
    pub(crate) fn leave_out(&mut self, hashes: impl IntoIterator<Item = String>) {
        for hash in hashes {
            let shown = self.showing.get(&hash).into_iter().flatten();
            let parts: BTreeSet<String> = shown.map(|(p, _)| p.clone()).collect();
            if !parts.is_empty() {
                self.left_out.entry(hash).or_default().extend(parts);
            }
        }
    }

    /// Nothing is left out of `part` any more.
    pub(crate) fn take_back(&mut self, part: &str) {
        self.left_out.retain(|_, parts| {
            parts.remove(part);
            !parts.is_empty()
        });
    }

    /// Whether a cancel left anything out of `part`.
    pub(crate) fn leaves_out(&self, part: &str) -> bool {
        self.left_out.values().any(|parts| parts.contains(part))
    }

    /// The bodies the loaded part `id` shows whose meshes aren't here.
    pub fn lacking(&self, id: &str) -> Vec<BodyKey> {
        let solids = self.parts.get(id).into_iter().flat_map(|p| &p.solids);
        solids
            .filter(|s| s.hash.is_some())
            .map(|s| (id.to_owned(), s.id.clone()))
            .filter(|k| !self.meshes.contains_key(k))
            .collect()
    }

    /// Notes that `key`'s mesh failed at `now`, to be asked for again
    /// after the next of [`MESH_RETRIES`]; false, and forgotten, once it
    /// has been tried that often.
    pub fn retry_mesh(&mut self, key: &BodyKey, now: Instant) -> bool {
        let tries = self.mesh_retries.get(key).map_or(0, |(n, _)| *n);
        let Some(after) = MESH_RETRIES.get(tries) else {
            self.mesh_retries.remove(key);
            return false;
        };
        let due = Some(now + *after);
        self.mesh_retries.insert(key.clone(), (tries + 1, due));
        true
    }

    /// The bodies whose meshes are due to be asked for again at `now`.
    pub fn take_mesh_retries(&mut self, now: Instant) -> Vec<BodyKey> {
        let mut out = Vec::new();
        for (key, (_, due)) in &mut self.mesh_retries {
            if due.is_some_and(|d| d <= now) {
                *due = None;
                out.push(key.clone());
            }
        }
        out
    }

    /// When the next mesh is due to be asked for again.
    pub fn mesh_retry_at(&self) -> Option<Instant> {
        self.mesh_retries.values().filter_map(|(_, due)| *due).min()
    }

    /// The sketches of `part` whose drawings are missing or older than
    /// the part, not already asked for at its revision, with that
    /// revision, now noted as asked for.
    pub fn ask_sketches(&mut self, part: &str) -> Vec<(BodyKey, String)> {
        let Some(p) = self.parts.get(part) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for f in p.features.iter().filter(|f| f.sketch.is_some()) {
            let key = (p.id.clone(), f.id.clone());
            let drawn = self
                .sketches
                .get(&key)
                .is_some_and(|d| d.revision == p.revision);
            if !drawn && self.sketches_asked.get(&key) != Some(&p.revision) {
                self.sketches_asked.insert(key.clone(), p.revision.clone());
                out.push((key, p.revision.clone()));
            }
        }
        out
    }

    /// An answer to asking for sketch `key` at `revision` came, or never
    /// will.
    pub fn sketch_answered(&mut self, key: &BodyKey, revision: &str) {
        if self.sketches_asked.get(key).is_some_and(|r| r == revision) {
            self.sketches_asked.remove(key);
        }
    }

    /// Keeps a sketch's drawing if it is still a sketch that solved, and
    /// the drawing is of the part as it is now, or the only one there is.
    pub fn take_sketch(&mut self, key: &BodyKey, d: Drawing) -> bool {
        let Some(p) = self.parts.get(&key.0) else {
            return false;
        };
        let solved = p.feature(&key.1).is_some_and(|f| f.sketch.is_some());
        let current = d.revision == p.revision || !self.sketches.contains_key(key);
        if !solved || !current {
            return false;
        }
        self.sketches.insert(key.clone(), Arc::new(d));
        self.generation += 1;
        true
    }

    /// The paths and helices of `part` whose drawings are missing or older
    /// than the part, not already asked for at its revision, with that
    /// revision, now noted as asked for.
    pub fn ask_paths(&mut self, part: &str) -> Vec<(BodyKey, String)> {
        let Some(p) = self.parts.get(part) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for f in p.features.iter().filter(|f| f.is_path()) {
            let key = (p.id.clone(), f.id.clone());
            let drawn = self
                .paths
                .get(&key)
                .is_some_and(|d| d.revision == p.revision);
            if !drawn && self.paths_asked.get(&key) != Some(&p.revision) {
                self.paths_asked.insert(key.clone(), p.revision.clone());
                out.push((key, p.revision.clone()));
            }
        }
        out
    }

    /// An answer to asking for path `key` at `revision` came, or never
    /// will.
    pub fn path_answered(&mut self, key: &BodyKey, revision: &str) {
        if self.paths_asked.get(key).is_some_and(|r| r == revision) {
            self.paths_asked.remove(key);
        }
    }

    /// Keeps a path's drawing if it is still a path that built, and the
    /// drawing is of the part as it is now, or the only one there is.
    pub fn take_path(&mut self, key: &BodyKey, d: crate::core::datums::PathDrawing) -> bool {
        let Some(p) = self.parts.get(&key.0) else {
            return false;
        };
        let built = p.feature(&key.1).is_some_and(Feature::is_path);
        let current = d.revision == p.revision || !self.paths.contains_key(key);
        if !built || !current {
            return false;
        }
        self.paths.insert(key.clone(), Arc::new(d));
        self.generation += 1;
        true
    }

    /// `part`'s revision, if its holes are missing or older than it and
    /// not already asked for at it, now noted as asked for.
    pub fn ask_holes(&mut self, part: &str) -> Option<String> {
        let p = self.parts.get(part)?;
        let listed = self
            .holes
            .get(part)
            .is_some_and(|t| t.revision == p.revision);
        if listed || self.holes_asked.get(part) == Some(&p.revision) {
            return None;
        }
        // One ask on its way per part: a newer revision is asked once it
        // comes (#849).
        if self.holes_asked.contains_key(part) {
            self.holes_again.insert(part.to_owned());
            return None;
        }
        let revision = p.revision.clone();
        self.holes_asked.insert(part.to_owned(), revision.clone());
        Some(revision)
    }

    /// An answer to asking for `part`'s holes at `revision` came, or
    /// never will.
    pub fn holes_answered(&mut self, part: &str, revision: &str) {
        if self.holes_asked.get(part).is_some_and(|r| r == revision) {
            self.holes_asked.remove(part);
        }
    }

    /// Keeps `part`'s holes if they are of the part as it is now, or the
    /// only ones there are.
    pub fn take_holes(&mut self, part: &str, t: crate::core::threads::HoleTable) -> bool {
        let Some(p) = self.parts.get(part) else {
            return false;
        };
        if t.revision != p.revision && self.holes.contains_key(part) {
            return false;
        }
        self.holes.insert(part.to_owned(), Arc::new(t));
        self.generation += 1;
        true
    }

    /// Drops every drawing, sketches' and paths': the display quality or
    /// the default unit changed. Returns the parts to ask again.
    pub fn clear_sketches(&mut self) -> Vec<String> {
        self.sketches.clear();
        self.sketches_asked.clear();
        self.paths.clear();
        self.paths_asked.clear();
        self.holes.clear();
        self.holes_asked.clear();
        self.holes_again.clear();
        self.generation += 1;
        self.parts.keys().cloned().collect()
    }

    /// Forgets a part, its meshes and its sketches.
    pub fn remove_part(&mut self, id: &str) {
        self.unshow(id);
        self.uses_moved = true;
        if self.opening.as_deref() == Some(id) {
            self.focus = self.opening.take();
        }
        if self.focus.as_deref() == Some(id) {
            self.gone = Some(id.to_owned());
        }
        self.parts.remove(id);
        self.listed.remove(id);
        self.meshes.retain(|(p, _), _| p != id);
        self.mesh_retries.retain(|(p, _), _| p != id);
        self.take_back(id);
        self.asked.retain(|(p, _), _| p != id);
        self.sketches.retain(|(p, _), _| p != id);
        self.sketches_asked.retain(|(p, _), _| p != id);
        self.paths.retain(|(p, _), _| p != id);
        self.paths_asked.retain(|(p, _), _| p != id);
        self.holes.remove(id);
        self.holes_asked.remove(id);
        self.holes_again.remove(id);
        self.generation += 1;
    }

    /// Keeps a fetched mesh if its body is still the current one, for
    /// every key that shows that body: the occurrences of it.
    pub fn take_mesh(&mut self, part: &str, body: WireBody) -> bool {
        let current = self
            .parts
            .get(part)
            .and_then(|p| p.solid(&body.feature))
            .and_then(|s| s.hash.as_deref());
        if current != Some(&body.hash) {
            return false;
        }
        match body.mesh.as_ref().map_or(0, |m| m.faults.len()) {
            0 => self.unmeshed.remove(&body.hash),
            n => self.unmeshed.insert(body.hash.clone(), n),
        };
        self.left_out.remove(&body.hash);
        let body = Arc::new(body);
        let showing: Vec<BodyKey> = self
            .showing
            .get(&body.hash)
            .map(|k| k.iter().cloned().collect())
            .unwrap_or_default();
        let faults = |b: &WireBody| b.mesh.as_ref().map_or(0, |m| m.faults.len());
        let mut quiet = true;
        for key in &showing {
            let was = self.meshes.insert(key.clone(), Arc::clone(&body));
            quiet &= was.map_or(0, |b| faults(&b)) == faults(&body);
        }
        if self.arrivals.last().is_some_and(|a| a.0 != self.generation) {
            self.arrivals.clear();
        }
        let taken = *self.taken.get_mut();
        let gone = self.arrivals.partition_point(|a| a.0 <= taken);
        self.arrivals.drain(..gone);
        self.generation += 1;
        self.quiet += u64::from(quiet);
        self.arrivals.push((self.generation, showing));
        true
    }

    /// The bodies whose meshes came since `generation`, when nothing else
    /// moved it: what a picker made then takes
    /// ([`crate::core::pick::Picker::take_arrived`]). `None` when
    /// something else did, or nothing came, or what came first was let go:
    /// what comes by a generation goes once it is asked from that one or a
    /// later one, so that not every key that ever came is kept.
    pub fn arrived(&self, generation: u64) -> Option<impl Iterator<Item = &BodyKey>> {
        self.taken.fetch_max(generation, Ordering::Relaxed);
        let n = usize::try_from(self.generation.checked_sub(generation)?).ok()?;
        let since = self.arrivals.get(self.arrivals.len().checked_sub(n)?..)?;
        // Generations only rise, so these two being in place the rest are.
        if since.first()?.0 != generation + 1 || since.last()?.0 != self.generation {
            return None;
        }
        Some(since.iter().flat_map(|(_, keys)| keys))
    }

    /// Moves whenever something the tree's rows are built from may have
    /// changed: the generation, less the meshes that came. Of a mesh the
    /// rows say only how many faces it left out, so one that leaves out as
    /// many as what it replaces (none, for the first) isn't counted, and
    /// the rows aren't built again for every batch that comes (#2474).
    pub fn tree_rev(&self) -> u64 {
        self.generation - self.quiet
    }

    /// The solids whose meshes left faces out, which draw as holes, and
    /// how many (#2419): each body once, however many occurrences show it,
    /// by its own part's solid when that is loaded.
    pub fn missing_faces(&self) -> Vec<(&BodyKey, usize)> {
        let mut out: Vec<(&BodyKey, usize)> = (self.unmeshed.iter())
            .filter_map(|(hash, n)| {
                let keys = self.showing.get(hash)?;
                let own = |k: &&BodyKey| self.parts.get(&k.0).is_some_and(|p| !p.assembly);
                Some((keys.iter().find(own).or_else(|| keys.first())?, *n))
            })
            .collect();
        out.sort();
        out
    }

    /// An entity's reference as a panel's row says it: `face 3c1f09ab of
    /// bracket/base`, what it is left out until its mesh has come. Anything
    /// but a stable name's is itself.
    pub fn said(&self, reference: &str) -> String {
        let whole = || reference.to_owned();
        let Some((of, name)) = reference.rsplit_once('/') else {
            return whole();
        };
        if name.len() != 32 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
            return whole();
        }
        let key = of
            .split_once('/')
            .map(|(p, b)| (p.to_owned(), b.to_owned()));
        let body = key.and_then(|k| self.mesh_of(&k));
        let mesh = body.and_then(|b| b.mesh.as_ref().ok());
        let same = |n: &[u8; 16]| ryucad::mesh::name_hex(n) == name;
        let what = match mesh {
            Some(m) if m.faces.iter().any(|f| same(&f.name)) => "face ",
            Some(m) if m.edges.iter().any(|(n, _)| same(n)) => "edge ",
            _ => "",
        };
        format!("{what}{} of {of}", &name[24..])
    }

    /// The mesh `key` is drawn with at the user's display quality: the
    /// flat view's body for the solid it lays flat, else its own.
    pub fn mesh_of(&self, key: &BodyKey) -> Option<&Arc<WireBody>> {
        match &self.flat {
            Some((k, m)) if k == key => Some(m),
            _ => self.meshes.get(key),
        }
    }

    /// Shows `body` as the flat of `key`'s solid, or (`None`) shows it
    /// folded again.
    pub fn show_flat(&mut self, flat: Option<(BodyKey, WireBody)>) {
        self.flat = flat.map(|(k, b)| (k, Arc::new(b)));
        self.generation += 1;
    }

    /// `key`'s mesh at `level`, if the window has it; the flat view's
    /// body at any level, since it comes at one.
    pub fn mesh_at(&self, key: &BodyKey, level: Quality) -> Option<Arc<WireBody>> {
        if let Some((k, m)) = &self.flat
            && k == key
        {
            return Some(Arc::clone(m));
        }
        let first = self.meshes.get(key)?;
        if lod::level_of(first, self.base) == level {
            return Some(Arc::clone(first));
        }
        self.levels.get(&(first.hash.clone(), level)).cloned()
    }

    /// What the GPU would hold of every mesh the window has, each body
    /// and level once ([`lod::gpu_bytes`]): what is drawn holds no more.
    /// Worked out once per generation and level taken.
    pub fn held_bytes(&self) -> u64 {
        let at = (self.generation, self.levels.len());
        let mut held = self.held.lock().expect("never poisoned");
        if let Some((g, b)) = *held
            && g == at
        {
            return b;
        }
        let mut seen = std::collections::HashSet::new();
        let b = (self.meshes.values().chain(self.levels.values()))
            .filter(|m| seen.insert(Arc::as_ptr(m)))
            .map(|m| lod::gpu_bytes(m))
            .sum();
        *held = Some((at, b));
        b
    }

    /// How many occurrences of solids the parts shown draw.
    pub fn drawn_count(&self) -> usize {
        self.shown()
            .iter()
            .filter_map(|p| self.parts.get(*p))
            .map(|p| p.solids.len())
            .sum()
    }

    /// Whether the window asks its daemon for a thumbnail of this model:
    /// not for one drawn coarse-first, whose render would mesh every
    /// occurrence at normal quality (#400).
    pub fn thumbnailed(&self) -> bool {
        self.drawn_count() <= lod::COARSE_FIRST
    }

    /// The level bodies' first meshes are fetched at: coarse when the
    /// parts shown draw more than [`lod::COARSE_FIRST`] occurrences of
    /// solids, else the user's display quality.
    pub fn fetch_level(&self) -> Quality {
        if self.drawn_count() > lod::COARSE_FIRST {
            Quality::Coarse
        } else {
            self.base
        }
    }

    /// The mesh picking and painting index faces in for a body whose
    /// first mesh is `first`: at the user's display quality once the
    /// window has that, else `first`.
    pub fn indexed<'a>(&'a self, first: &'a Arc<WireBody>) -> &'a Arc<WireBody> {
        if lod::level_of(first, self.base) == self.base {
            return first;
        }
        self.levels
            .get(&(first.hash.clone(), self.base))
            .unwrap_or(first)
    }

    /// The levels of `wanted` to fetch, each body's once, now noted as
    /// asked for, in the order given.
    pub fn ask_levels(
        &mut self,
        wanted: Vec<(BodyKey, Quality)>,
    ) -> Vec<(BodyKey, String, Quality)> {
        let mut out = Vec::new();
        for (key, level) in wanted {
            // The flat view's body comes at one level only.
            if self.flat.as_ref().is_some_and(|(k, _)| *k == key) {
                continue;
            }
            let Some(first) = self.meshes.get(&key) else {
                continue;
            };
            let (hash, fetched) = (first.hash.clone(), lod::level_of(first, self.base));
            let at = (hash.clone(), level);
            if level == fetched || self.levels.contains_key(&at) || self.levels_asked.contains(&at)
            {
                continue;
            }
            self.levels_asked.insert(at);
            out.push((key, hash, level));
        }
        out
    }

    /// A fetched level came, or never will: keeps it if its body is one
    /// the window still has.
    pub fn take_level(&mut self, body: WireBody, level: Quality) -> bool {
        let at = (body.hash.clone(), level);
        self.levels_asked.remove(&at);
        if !self.meshes.values().any(|m| m.hash == body.hash) || body.mesh.is_err() {
            return false;
        }
        // Only the user's display quality changes what picking reads
        // ([`Model::drawn`]), and a picker takes it in place: a new one at
        // 100,000 occurrences took over a tenth of a second in a frame.
        let hash = body.hash.clone();
        self.levels.insert(at, Arc::new(body));
        if level == self.base {
            self.reindexed.push(hash);
        }
        true
    }

    /// A point clicked on `entity` (in the shown model's frame) as a pin
    /// keeps it: in the frame of the entity's own part, so the pin moves
    /// with an occurrence (`<asm>/<path>/<solid>/<name>`).
    pub fn pin_point(&self, entity: &str, at: [f64; 3]) -> [f64; 3] {
        let steps: Vec<&str> = entity.split('/').collect();
        if steps.len() < 3 {
            return at;
        }
        let key = (steps[0].to_owned(), steps[1..steps.len() - 1].join("/"));
        self.pose(&key).unapply(at)
    }

    /// Where what a redline mark's `on` names is drawn (design 423): an
    /// occurrence's (`<asm>/<path>`) pose, through any solid it places, or
    /// a part's own solid (`<part>/<founder>`), where its part puts it.
    pub fn placed_on(&self, on: &str) -> Pose {
        let (part, path) = on.split_once('/').unwrap_or((on, ""));
        let Some(p) = self.parts.get(part).filter(|p| p.assembly) else {
            return Pose::IDENTITY;
        };
        let solid = p
            .occurrences
            .iter()
            .find(|o| o.path == path)
            .and_then(|o| o.solids.first())
            .map(|(s, _)| s.clone());
        match solid {
            Some(s) => self.pose(&(part.to_owned(), format!("{path}/{s}"))),
            None => Pose::IDENTITY,
        }
    }

    /// What a redline face stroke drawn on `key`'s body names as `on`: an
    /// occurrence's `<asm>/<path>` (its solid dropped), else
    /// `<part>/<founder>`.
    pub fn on_of(&self, key: &BodyKey) -> String {
        let path = self
            .parts
            .get(&key.0)
            .filter(|p| p.assembly)
            .and_then(|p| p.path_of(&key.1));
        match path {
            Some(path) => format!("{}/{path}", key.0),
            None => format!("{}/{}", key.0, key.1),
        }
    }

    /// Where `key`'s body is drawn: its occurrence's pose in an assembly
    /// (moved with its instance while it is dragged), else where its part
    /// puts it.
    pub fn pose(&self, key: &BodyKey) -> Pose {
        let Some(p) = self.parts.get(&key.0).filter(|p| p.assembly) else {
            return Pose::IDENTITY;
        };
        let Some((o, _)) = p.occurrence(&key.1) else {
            return Pose::IDENTITY;
        };
        let at = o.pose();
        let instance = o.path.split('/').next().unwrap_or_default();
        let dragged = self.preview.get(&(p.id.clone(), instance.to_owned()));
        let was = p
            .feature(instance)
            .and_then(|f| f.instance.as_ref())
            .and_then(|i| i.pose);
        let at = match (dragged, was) {
            // Where the occurrence is relative to its instance stays.
            (Some(now), Some(was)) => Pose {
                origin: now.apply(was.unapply(at.origin)),
                x: now.turn(was.unturn(at.x)),
                y: now.turn(was.unturn(at.y)),
                z: now.turn(was.unturn(at.z)),
            },
            _ => at,
        };
        // An explode moves it after its pose, for display only.
        match self
            .exploded
            .as_ref()
            .filter(|(asm, _)| *asm == p.id)
            .and_then(|(_, offsets)| offsets.get(&o.path))
        {
            Some(off) => Pose {
                origin: off.apply(at.origin),
                x: off.turn(at.x),
                y: off.turn(at.y),
                z: off.turn(at.z),
            },
            None => at,
        }
    }

    /// The assembly and occurrence path an entity reference of an
    /// assembly's occurrence names (`<asm>/<path>/<solid>/<name>`, or
    /// `<asm>/<path>` itself): the longest of its occurrences' paths it
    /// starts with.
    pub fn occurrence_path(&self, reference: &str) -> Option<(String, String)> {
        let (asm, rest) = reference.split_once('/')?;
        let p = self.parts.get(asm).filter(|p| p.assembly)?;
        p.occurrences
            .iter()
            .map(|o| o.path.as_str())
            .filter(|path| rest == *path || rest.starts_with(&format!("{path}/")))
            .max_by_key(|path| path.len())
            .map(|path| (asm.to_owned(), path.to_owned()))
    }

    /// Every occurrence of the project's own `part` in `asm`, by reference
    /// (`<asm>/<path>`), where the window shows `asm`; else none. An
    /// assembly's are the instances that place it, at any depth.
    pub fn instances_of(&self, asm: &str, part: &str) -> Vec<String> {
        let Some(p) = self.parts.get(asm).filter(|_| self.shown().contains(&asm)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if !self.parts.get(part).is_some_and(|p| p.assembly) {
            let mine = |o: &&Occurrence| o.part == part && o.project.is_none();
            out.extend(
                p.occurrences
                    .iter()
                    .filter(mine)
                    .map(|o| format!("{asm}/{}", o.path)),
            );
            return out;
        }
        // An assembly that holds itself is refused, so this ends; the
        // depth is bounded all the same.
        let mut next = vec![(p, asm.to_owned(), 0)];
        while let Some((p, at, depth)) = next.pop() {
            // An instance's own path, and those of a pattern's copies of it
            // (`ring:1/pin`).
            let copies = p.features.iter().flat_map(|f| &f.copies);
            let ids = p.features.iter().map(|f| &f.id).chain(copies);
            for path in ids {
                let id = path.rsplit('/').next().unwrap_or(path);
                let placed = p.feature(id).and_then(|f| f.instance.as_ref());
                let Some(i) = placed.filter(|i| i.project.is_none()) else {
                    continue;
                };
                let at = format!("{at}/{path}");
                match self.parts.get(&i.part) {
                    _ if i.part == part => out.push(at),
                    Some(q) if depth < 64 => next.push((q, at, depth + 1)),
                    _ => {}
                }
            }
        }
        out.sort();
        out
    }

    /// Sets where the explode drawn moves `part`'s occurrences (`None`
    /// for no explode); returns whether anything moved.
    pub fn explode(
        &mut self,
        moved: Option<(String, BTreeMap<String, ryucad::explode::Offset>)>,
    ) -> bool {
        let moved = moved.filter(|(_, m)| !m.is_empty());
        if self.exploded == moved {
            return false;
        }
        self.exploded = moved;
        self.poses += 1;
        true
    }

    /// The middle of each occurrence's box of `part` (an assembly), where
    /// its assembly puts it, by path: where explode trails start.
    pub fn middles(&self, part: &str) -> BTreeMap<String, [f64; 3]> {
        let mut boxes: BTreeMap<String, ([f64; 3], [f64; 3])> = BTreeMap::new();
        let Some(p) = self.parts.get(part).filter(|p| p.assembly) else {
            return BTreeMap::new();
        };
        for (key, mesh) in self.meshes.iter().filter(|(k, _)| k.0 == part) {
            let Some((o, _)) = p.occurrence(&key.1) else {
                continue;
            };
            let path = o.path.as_str();
            let Ok(m) = &mesh.mesh else { continue };
            let at = o.pose();
            for q in &m.positions {
                let w = at.apply([0, 1, 2].map(|k| m.origin[k] + f64::from(q[k])));
                let b = boxes.entry(path.to_owned()).or_insert((w, w));
                for (k, x) in w.iter().enumerate() {
                    b.0[k] = b.0[k].min(*x);
                    b.1[k] = b.1[k].max(*x);
                }
            }
        }
        boxes
            .into_iter()
            .map(|(p, (lo, hi))| (p, [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0)))
            .collect()
    }

    /// The assembly and instance a drag on `key`'s body moves, or why it
    /// can't: a part isn't placed, a pattern's copy moves with its seed,
    /// a fixed instance and one its mates hold all round don't move.
    pub fn movable(&self, key: &BodyKey) -> Result<(String, String), String> {
        let p = self
            .parts
            .get(&key.0)
            .filter(|p| p.assembly)
            .ok_or_else(|| format!("{} is a part: only an assembly's instances move", key.0))?;
        let instance = key.1.split('/').next().unwrap_or_default();
        if instance.contains(':') {
            return Err(format!(
                "{instance} is a pattern's copy: it moves with its seed"
            ));
        }
        let placed = p
            .feature(instance)
            .and_then(|f| f.instance.as_ref())
            .ok_or_else(|| format!("{instance} isn't an instance of {}", p.id))?;
        if placed.fixed {
            return Err(format!(
                "{instance} is fixed: free it with --fixed false to move it"
            ));
        }
        if placed.solve.as_ref().is_some_and(|(_, dof)| *dof == 0) {
            return Err(format!("{instance} has no freedom left: its mates hold it"));
        }
        Ok((p.id.clone(), instance.to_owned()))
    }

    /// Drops every mesh: the display quality changed.
    pub fn clear_meshes(&mut self) -> Vec<BodyKey> {
        self.meshes.clear();
        self.unmeshed.clear();
        self.asked.clear();
        self.mesh_retries.clear();
        self.left_out.clear();
        self.levels.clear();
        self.levels_asked.clear();
        self.reindexed.clear();
        self.generation += 1;
        self.parts
            .values()
            .flat_map(|p| {
                p.solids
                    .iter()
                    .filter(|s| s.hash.is_some())
                    .map(|s| (p.id.clone(), s.id.clone()))
            })
            .collect()
    }

    /// The part the Part section, Parameters and Releases follow (#741):
    /// the chosen feature's, unless the window is focused on another part
    /// (#869: the choice is stale), else the one part the window shows,
    /// else the first.
    pub fn followed_part(&self, chosen: Option<&BodyKey>) -> Option<String> {
        let focused = self
            .focus
            .as_deref()
            .filter(|f| self.parts.contains_key(*f));
        chosen
            .map(|k| k.0.clone())
            .filter(|p| focused.is_none_or(|f| f == p))
            .or_else(|| match self.shown().as_slice() {
                [one] => Some((*one).to_owned()),
                _ => None,
            })
            .or_else(|| self.parts.keys().next().cloned())
    }

    /// Whether a choice on `part` is stale (#1027, as #869 for the Part
    /// tile): the window is focused on another part, which doesn't place
    /// `part` at any depth. With nothing focused it never is.
    pub fn choice_is_hidden(&self, part: &str) -> bool {
        let Some(f) = self
            .focus
            .as_deref()
            .filter(|f| self.parts.contains_key(*f))
        else {
            return false;
        };
        let mut seen = std::collections::BTreeSet::new();
        let mut next = vec![f];
        while let Some(p) = next.pop() {
            if p == part {
                return false;
            }
            if !seen.insert(p) {
                continue;
            }
            if let Some(q) = self.parts.get(p) {
                next.extend(
                    q.features
                        .iter()
                        .filter_map(|x| Some(x.instance.as_ref()?.part.as_str())),
                );
            }
        }
        true
    }

    /// The parts the window shows: its focus, else the project's one root
    /// assembly (one nothing places), else every part that isn't an
    /// assembly, as the daemon has it.
    pub fn shown(&self) -> Vec<&str> {
        if let Some(f) = &self.focus
            && self.parts.contains_key(f)
        {
            return vec![f.as_str()];
        }
        if !self.model_parts.is_empty() {
            return self.model_parts.iter().map(String::as_str).collect();
        }
        let placed: std::collections::BTreeSet<&str> = self
            .parts
            .values()
            .flat_map(|p| {
                p.features
                    .iter()
                    .filter_map(|f| Some(f.instance.as_ref()?.part.as_str()))
            })
            .collect();
        let roots: Vec<&str> = self
            .parts
            .values()
            .filter(|p| p.assembly && !placed.contains(p.id.as_str()))
            .map(|p| p.id.as_str())
            .collect();
        match roots.as_slice() {
            [one] => vec![one],
            _ => self
                .parts
                .values()
                .filter(|p| !p.assembly)
                .map(|p| p.id.as_str())
                .collect(),
        }
    }

    /// Works out who uses what again, where it may have moved.
    pub(crate) fn follow_uses(&mut self) {
        if std::mem::take(&mut self.uses_moved) {
            let parts = self.listed.iter().map(|(id, l)| {
                // One that came since places nothing yet.
                let uses = (self.placing.as_ref())
                    .map(|p| p.get(id).into_iter().flatten().map(|(p, _)| p.as_str()));
                (id.as_str(), l.assembly, uses)
            });
            let uses = crate::core::route::Uses::new(parts);
            // `part.uses` is asked again after any change that may move it,
            // and mostly says the same: nothing is drawn again for that.
            if self.uses != uses {
                self.uses = uses;
                self.generation += 1;
            }
        }
    }

    /// Whether `part` is an assembly, loaded or only listed.
    pub fn is_assembly(&self, part: &str) -> bool {
        match self.parts.get(part) {
            Some(p) => p.assembly,
            None => self.listed.get(part).is_some_and(|l| l.assembly),
        }
    }

    /// The label assembly `asm`, when it is loaded, places `part` at,
    /// where it places it at no working copy: `label A`.
    pub fn placed_at(&self, asm: &str, part: &str) -> Option<&str> {
        let mut at = (self.parts.get(asm)?.features.iter())
            .filter_map(|f| f.instance.as_ref())
            .filter(|i| i.project.is_none() && i.part == part)
            .map(|i| i.rev.as_str());
        let first = at.next()?;
        (first != "working" && at.all(|r| r != "working")).then_some(first)
    }

    /// Opens `part` (`None`: the project's model), or has it wait in
    /// [`Model::opening`] until it is loaded. A newer opening replaces one
    /// that waits.
    pub fn open(&mut self, part: Option<String>) -> Opened {
        self.opening = None;
        if self.focus == part {
            return Opened::Already;
        }
        if part.as_ref().is_some_and(|p| !self.parts.contains_key(p)) {
            self.opening = part;
            return Opened::Waits;
        }
        self.focus = part;
        self.gone = None;
        self.generation += 1;
        Opened::Now
    }

    /// What the window has open, by name (#2403): the one part or assembly
    /// it shows, or the project's model when that is several parts. `None`
    /// while there are no parts.
    pub fn open_name(&self) -> Option<&str> {
        match self.shown().as_slice() {
            [] => None,
            [one] => Some(one),
            _ => Some(WHOLE_PROJECT),
        }
    }

    /// The icon of what [`Model::open_name`] names: a part's or an
    /// assembly's; none for several parts.
    pub fn open_icon(&self) -> Option<&'static str> {
        let shown = self.shown();
        let [one] = shown.as_slice() else { return None };
        Some(match self.is_assembly(one) {
            true => "assembly",
            false => "part",
        })
    }

    /// The drawings of the sketches the window shows: those of the parts
    /// it shows. An assembly holds none, so its view shows none, as a
    /// render of it doesn't (issue #95).
    pub fn drawn_sketches(&self) -> impl Iterator<Item = (&BodyKey, &Arc<Drawing>)> {
        let shown = self.shown();
        self.sketches
            .iter()
            .filter(move |(k, _)| shown.contains(&k.0.as_str()))
    }

    /// What hiding `key`'s body hides, as `visibility.set` names it: its
    /// occurrence in an assembly (`<asm>/<path>`), else its solid
    /// (`<part>/<solid>`).
    pub fn leaf(&self, key: &BodyKey) -> String {
        let path = self
            .parts
            .get(&key.0)
            .filter(|p| p.assembly)
            .and_then(|p| p.path_of(&key.1));
        match path {
            Some(path) => format!("{}/{path}", key.0),
            None => format!("{}/{}", key.0, key.1),
        }
    }

    /// The body `reference` is, or that the face, edge or vertex it names
    /// is on; `None` for an instance's, and for what has no mesh here.
    pub fn body_named(&self, reference: &str) -> Option<BodyKey> {
        let body = |r: &str| {
            let (part, rest) = r.split_once('/')?;
            let key = (part.to_owned(), rest.to_owned());
            self.meshes.contains_key(&key).then_some(key)
        };
        body(reference).or_else(|| body(reference.rsplit_once('/')?.0))
    }

    /// Whether everything `reference` reaches is hidden: an assembly's
    /// occurrences under an instance path (`<asm>/<path>`), or a part's
    /// solid (`<part>/<solid>`). `false` when it reaches nothing.
    pub fn all_hidden(&self, reference: &str) -> bool {
        self.all_among(reference, &self.hidden)
    }

    /// Whether everything `reference` reaches was made see-through by
    /// hand; `reference` as [`Model::all_hidden`]'s.
    pub fn all_see_through(&self, reference: &str) -> bool {
        self.all_among(reference, &self.see_through)
    }

    /// Whether every leaf `reference` reaches is in `leaves`.
    fn all_among(&self, reference: &str, set: &BTreeSet<String>) -> bool {
        let Some((part, rest)) = reference.split_once('/') else {
            return false;
        };
        let Some(p) = self.parts.get(part) else {
            return false;
        };
        if !p.assembly {
            return set.contains(reference);
        }
        let mut leaves = p
            .occurrences
            .iter()
            .filter(|o| o.path == rest || o.path.starts_with(&format!("{rest}/")))
            .map(|o| format!("{part}/{}", o.path))
            .peekable();
        leaves.peek().is_some() && leaves.all(|l| set.contains(&l))
    }

    /// Whether `key`'s body is hidden.
    pub fn is_hidden(&self, key: &BodyKey) -> bool {
        !self.hidden.is_empty() && self.hidden.contains(&self.leaf(key))
    }

    /// The meshes the window draws, each where it is: those of the parts
    /// it shows, less what it hides.
    pub fn drawn(&self) -> impl Iterator<Item = (&BodyKey, &Arc<WireBody>, Pose)> {
        self.shown_meshes(false)
    }

    /// Whether `key`'s body is a sheet (ryucad 18): a part's solid its
    /// report says is, or an occurrence's its assembly's report says is.
    pub fn is_sheet(&self, key: &BodyKey) -> bool {
        self.parts
            .get(&key.0)
            .and_then(|p| p.solid(&key.1))
            .is_some_and(|s| s.sheet)
    }

    /// Which tint `key`'s cut faces take ([`Solid::tint`]).
    pub fn tint(&self, key: &BodyKey) -> u8 {
        let solid = self.parts.get(&key.0).and_then(|p| p.solid(&key.1));
        solid.map_or(0, |s| s.tint)
    }

    /// The meshes of the parts the window shows that it hides: what
    /// Shift+Tab may show again.
    pub fn hidden_drawn(&self) -> impl Iterator<Item = (&BodyKey, &Arc<WireBody>, Pose)> {
        self.shown_meshes(true)
    }

    /// Those of [`Model::drawn`] whose keys are `keys`, in their order.
    pub fn drawn_of<'a>(
        &'a self,
        keys: impl Iterator<Item = &'a BodyKey>,
    ) -> impl Iterator<Item = (&'a BodyKey, &'a Arc<WireBody>, Pose)> {
        let shown = self.shown();
        keys.filter(move |k| shown.contains(&k.0.as_str()) && !self.is_hidden(k))
            .filter_map(|k| Some((k, self.indexed(self.mesh_of(k)?), self.pose(k))))
    }

    fn shown_meshes(&self, hidden: bool) -> impl Iterator<Item = (&BodyKey, &Arc<WireBody>, Pose)> {
        let shown = self.shown();
        self.meshes
            .iter()
            .filter(move |(k, _)| shown.contains(&k.0.as_str()) && self.is_hidden(k) == hidden)
            .map(|(k, m)| {
                let m = self.mesh_of(k).unwrap_or(m);
                (k, self.indexed(m), self.pose(k))
            })
    }

    /// The frames of the mate `key` names, as its assembly's solve placed
    /// them: only while that assembly is shown, since they are in its
    /// frame and mean nothing on another part (issue #210).
    pub fn mate_frames(&self, key: &BodyKey) -> Option<[Pose; 2]> {
        if !self.shown().contains(&key.0.as_str()) {
            return None;
        }
        self.parts
            .get(&key.0)?
            .feature(&key.1)?
            .mate
            .as_ref()?
            .frames
    }

    /// The limits of the mate `key` names, when it is a mate shown.
    pub fn mate_limits(&self, key: &BodyKey) -> Option<MateLimits> {
        if !self.shown().contains(&key.0.as_str()) {
            return None;
        }
        Some(
            self.parts
                .get(&key.0)?
                .feature(&key.1)?
                .mate
                .as_ref()?
                .limits,
        )
    }

    /// The bodies choosing `key` frames: in an assembly, every solid of
    /// every occurrence under the instance (or pattern) it names, at any
    /// depth (issue #107); else the solid it shows in, or itself (a
    /// sketch).
    pub fn framed(&self, key: &BodyKey) -> Vec<BodyKey> {
        if let Some(p) = self.parts.get(&key.0).filter(|p| p.assembly) {
            let (path, copy) = (format!("{}/", key.1), format!("{}:", key.1));
            let under: Vec<BodyKey> = p
                .solids
                .iter()
                .filter(|s| s.id.starts_with(&path) || s.id.starts_with(&copy))
                .map(|s| (key.0.clone(), s.id.clone()))
                .collect();
            if !under.is_empty() {
                return under;
            }
        }
        vec![self.solid_of(key).unwrap_or_else(|| key.clone())]
    }

    /// The bodies of the occurrences an occurrence reference names
    /// (`<asm>/<path>`): every solid of every occurrence at that path or
    /// under it. Nothing for any other reference, so a selection holding
    /// one paints and frames what it places (a BOM line's occurrences).
    pub fn occurrence_bodies(&self, reference: &str) -> Vec<BodyKey> {
        (self.bodies_among(&[reference]).into_iter())
            .map(|(key, _)| key)
            .collect()
    }

    /// The bodies `refs` cover, as [`Model::occurrence_bodies`] of each,
    /// every body once with the index of the last reference covering it.
    /// One pass over the solids of each assembly named, however many
    /// references name it (#2428); with few, a solid whose key starts as
    /// none of them is passed over before its key is split (#2530).
    pub fn bodies_among(&self, refs: &[&str]) -> Vec<(BodyKey, usize)> {
        let mut named: BTreeMap<&str, HashMap<&str, usize>> = BTreeMap::new();
        for (i, r) in refs.iter().enumerate() {
            if let Some((asm, path)) = r.split_once('/') {
                named.entry(asm).or_default().insert(path, i);
            }
        }
        let mut out = Vec::new();
        for (asm, paths) in named {
            let Some(p) = self.parts.get(asm).filter(|p| p.assembly) else {
                continue;
            };
            let few: Vec<&str> = match paths.len() {
                0..=8 => paths.keys().copied().collect(),
                _ => Vec::new(),
            };
            for s in &p.solids {
                if !few.is_empty() && !few.iter().any(|path| s.id.starts_with(path)) {
                    continue;
                }
                let Some((o, _)) = p.split_key(&s.id) else {
                    continue;
                };
                // The occurrence itself, and everything it is under.
                let last = (o.path.match_indices('/').map(|(i, _)| i))
                    .chain([o.path.len()])
                    .filter_map(|end| paths.get(&o.path[..end]))
                    .max();
                if let Some(i) = last {
                    out.push(((asm.to_owned(), s.id.clone()), *i));
                }
            }
        }
        out
    }

    /// The solid a feature shows in: its own, or the first the model
    /// shows of those it acts on.
    pub fn solid_of(&self, key: &BodyKey) -> Option<BodyKey> {
        let p = self.parts.get(&key.0)?;
        let s = p.solids_of(&key.1).into_iter().next()?;
        Some((key.0.clone(), s.id.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2428: many references at once cover what each covers alone, the
    /// last one winning.
    #[test]
    fn bodies_among_answers_as_one_by_one() {
        let occurrence = |path: &str| {
            json!({"path": path, "part": "bolt", "solids": [
                       {"solid": "shank", "hash": "h"}, {"solid": "nut", "hash": "n"}],
                   "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
        };
        let paths = ["s1/b1", "s1/b2", "s1/in/b1", "s10/b1", "row:1/s1/b1", "b"];
        let mut m = Model::default();
        for asm in ["top", "other"] {
            m.apply_part(&json!({"part": asm, "revision": "r", "kind": "assembly",
                "features": [], "occurrences": paths.map(occurrence)}));
        }
        m.apply_part(&json!({"part": "bolt", "revision": "r", "features": [
            {"id": "shank", "type": "cylinder", "ok": true, "hash": "1"}],
            "solids": [{"solid": "shank", "features": ["shank"], "hash": "1"}]}));
        // What one reference covers, solid by solid.
        let alone = |r: &str| -> BTreeSet<BodyKey> {
            let Some((asm, at)) = r.split_once('/') else {
                return BTreeSet::new();
            };
            (["top", "other"].iter().filter(|a| **a == asm))
                .flat_map(|a| paths.iter().map(move |p| (a, p)))
                .filter(|(_, p)| **p == at || p.starts_with(&format!("{at}/")))
                .flat_map(|(a, p)| ["shank", "nut"].map(|s| ((*a).to_owned(), format!("{p}/{s}"))))
                .collect()
        };
        let refs = [
            "top/s1",
            "top/s1/b2",
            "top/s1/in",
            "top/s10",
            "top/s",
            "top/row:1",
            "top/row:1/s1",
            "top/b",
            "other/s1",
            "top",
            "bolt/shank",
            "top/s1/b1/shank/0123",
            "gone/s1",
        ];
        for a in refs {
            for b in refs {
                for c in refs {
                    let mut want: BTreeMap<BodyKey, usize> = BTreeMap::new();
                    for (i, r) in [a, b, c].iter().enumerate() {
                        want.extend(alone(r).into_iter().map(|k| (k, i)));
                    }
                    let got = m.bodies_among(&[a, b, c]);
                    let n = got.len();
                    let got: BTreeMap<BodyKey, usize> = got.into_iter().collect();
                    assert_eq!(got.len(), n, "each body once: {a} {b} {c}");
                    assert_eq!(got, want, "{a} {b} {c}");
                }
            }
        }
        // Past the few whose starts are compared, the same.
        let many: Vec<String> = (0..20).map(|k| format!("top/gone{k}")).collect();
        let keys = |refs: &[&str]| -> BTreeSet<BodyKey> {
            m.bodies_among(refs).into_iter().map(|(k, _)| k).collect()
        };
        for r in refs {
            let mut all: Vec<&str> = many.iter().map(String::as_str).collect();
            all.push(r);
            assert_eq!(keys(&all), keys(&[r]), "{r}");
        }
        assert_eq!(m.bodies_among(&["top/s1"]).len(), 6);
        assert!(m.bodies_among(&[]).is_empty());
    }

    #[test]
    fn a_mates_limits_draw_an_arc_or_a_bar_on_its_frame() {
        let a = Pose::IDENTITY;
        let frames = [a, a];
        // An angle from -90° to 90°: an arc through +x, ticks at both ends.
        let l = MateLimits {
            angle: Some((
                Some(-core::f64::consts::FRAC_PI_2),
                Some(core::f64::consts::FRAC_PI_2),
            )),
            distance: None,
        };
        let lines = limit_lines(&frames, &l, 1.0);
        assert_eq!(lines.len(), 3, "an arc and two ticks");
        let arc = &lines[0];
        let near = |p: [f64; 3], q: [f64; 3]| (0..3).all(|k| (p[k] - q[k]).abs() < 1e-12);
        assert!(near(arc[0], [0.0, -0.8, 0.0]) && near(*arc.last().unwrap(), [0.0, 0.8, 0.0]));
        assert!(arc.iter().any(|p| near(*p, [0.8, 0.0, 0.0])));
        assert_eq!(lines[1], vec![[0.0; 3], arc[0]]);
        // One-sided: the tick alone.
        let one = MateLimits {
            angle: Some((None, Some(0.0))),
            distance: None,
        };
        assert_eq!(
            limit_lines(&frames, &one, 1.0),
            [vec![[0.0; 3], [0.8, 0.0, 0.0]]]
        );
        // A distance from -1 to 2 along z: a bar, and a cross tick at each end.
        let d = MateLimits {
            angle: None,
            distance: Some((Some(-1.0), Some(2.0))),
        };
        let lines = limit_lines(&frames, &d, 1.0);
        assert_eq!(lines[0], vec![[0.0, 0.0, -1.0], [0.0, 0.0, 2.0]]);
        assert_eq!(lines[1], vec![[-0.1, 0.0, -1.0], [0.1, 0.0, -1.0]]);
        assert_eq!(lines.len(), 3);
        assert!(limit_lines(&frames, &MateLimits::default(), 1.0).is_empty());
    }

    #[test]
    fn inserts_and_deletes_are_read_and_named() {
        use serde_json::json;
        let mut m = Model::default();
        m.apply_part(&json!({"part": "e", "revision": "r", "features": [
            {"id": "brd", "type": "insert", "ok": true, "hash": "1", "solids": ["brd", "brd/base"],
             "insert": {"of": "pcb", "rev": {"label": "A"}, "count": 2,
                        "solids": [{"key": "brd/base"}, {"key": "brd/boss"}]},
             "warnings": [{"code": "insert_obsolete"}]},
            {"id": "nub", "type": "box", "ok": true, "hash": "2", "solids": ["brd/base"],
             "operation": "join"},
            {"id": "d", "type": "delete_body", "ok": true, "hash": "3",
             "delete_body": {"solids": ["brd/boss"]}},
            // Only how it is named is read here: a second delete of the
            // whole family wouldn't build after d.
            {"id": "d2", "type": "delete_body", "ok": true, "hash": "4",
             "delete_body": {"solids": ["brd/base", "brd/boss"]}},
            {"id": "imp", "type": "import", "ok": true, "hash": "5", "solids": ["imp"],
             "import": {"file": "imports/n.step", "blake3": "00", "body": 0, "flattened": true}}],
          "solids": [
            {"solid": "brd/base", "ok": true, "features": ["brd", "nub"], "hash": "2"},
            {"solid": "imp", "ok": true, "features": ["imp"], "hash": "5", "reference": true}]}));
        let p = &m.parts["e"];
        let i = p.feature("brd").unwrap().insert.clone().unwrap();
        assert_eq!(
            (i.of(), i.rev_text(), i.count),
            ("pcb".to_owned(), "label A obsolete".to_owned(), Some(2))
        );
        // An insert founds no solid of its own: forms never offer its ID.
        assert!(!p.feature("brd").unwrap().founds());
        assert_eq!(p.founders(), ["imp"]);
        assert_eq!(
            p.inserted("brd")
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["brd/base"]
        );
        // A delete names keys, or an insert whose every solid it takes.
        let named = |f: &str| p.feature(f).unwrap().delete.as_ref().unwrap().text();
        assert_eq!(named("d"), "brd/boss");
        assert_eq!(named("d2"), "brd");
        assert!(p.feature("imp").unwrap().import.as_ref().unwrap().flattened);
        assert!(p.solid("imp").unwrap().reference);
    }

    #[test]
    fn a_pins_point_is_in_its_entity_s_own_part_s_frame() {
        let m = Model::default();
        // A part's entity: its own frame is the shown one.
        assert_eq!(
            m.pin_point("p/base/0123456789abcdef0123456789abcdef", [1.0, 2.0, 3.0]),
            [1.0, 2.0, 3.0]
        );
    }
    use serde_json::json;

    #[test]
    fn the_followed_part_is_the_chosen_ones_else_the_shown_one() {
        let mut m = Model::default();
        for id in ["ann-block", "bolt"] {
            m.apply_part(&json!({"part": id, "revision": "r", "features": []}));
        }
        m.focus = Some("bolt".into());
        assert_eq!(m.followed_part(None).as_deref(), Some("bolt"));
        let k = ("ann-block".to_owned(), "b".to_owned());
        // #869: a choice on a part the window no longer shows is stale.
        assert_eq!(m.followed_part(Some(&k)).as_deref(), Some("bolt"));
        // Once its part is shown again, the choice wins.
        m.focus = Some("ann-block".into());
        assert_eq!(m.followed_part(Some(&k)).as_deref(), Some("ann-block"));
        m.focus = None;
        // Both shown: no one part, so the first.
        assert_eq!(m.followed_part(None).as_deref(), Some("ann-block"));
        // Nothing focused, so the choice wins (#741), whatever is shown.
        let b = ("bolt".to_owned(), "b".to_owned());
        assert_eq!(m.followed_part(Some(&b)).as_deref(), Some("bolt"));
    }

    /// #2403: the tab and the title name what is drawn, never a part that
    /// isn't there.
    #[test]
    fn what_is_open_has_a_name() {
        let mut m = Model::default();
        assert_eq!(m.open_name(), None);
        m.apply_part(&json!({"part": "bolt", "revision": "r", "features": []}));
        assert_eq!(m.open_name(), Some("bolt"), "the only part");
        assert_eq!(m.open_icon(), Some("part"));
        m.apply_part(&json!({"part": "nut", "revision": "r", "features": []}));
        assert_eq!(m.open_name(), Some("Whole project"));
        assert_eq!(m.open_icon(), None);
        m.focus = Some("nut".into());
        assert_eq!(m.open_name(), Some("nut"));
        // The open part gone, the project's model shows, and undone, it
        // does again.
        m.remove_part("nut");
        m.apply_part(&json!({"part": "pin", "revision": "r", "features": []}));
        assert_eq!(m.open_name(), Some("Whole project"));
        assert_eq!(m.gone.as_deref(), Some("nut"));
        m.apply_part(&json!({"part": "nut", "revision": "r", "features": []}));
        assert_eq!((m.open_name(), &m.gone), (Some("nut"), &None));
        m.remove_part("nut");
        assert_eq!(m.open(None), Opened::Now);
        assert_eq!(m.gone, None);
        m.apply_part(&json!({"part": "rig", "kind": "assembly", "revision": "r", "features": []}));
        assert_eq!(m.open_name(), Some("rig"), "the root assembly");
        assert_eq!(m.open_icon(), Some("assembly"));
    }

    /// #2403: a part that isn't loaded waits to open, and until then what
    /// was open is what is drawn and named.
    #[test]
    fn a_part_not_loaded_waits_to_open() {
        let empty = |id: &str| json!({"part": id, "revision": "r", "features": []});
        let mut m = Model::default();
        for id in ["bolt", "nut"] {
            m.apply_part(&empty(id));
        }
        let some = |s: &str| Some(s.to_owned());
        assert_eq!(m.open(some("bolt")), Opened::Now);
        assert_eq!(m.open(some("bolt")), Opened::Already);
        let drawn = m.generation;
        assert_eq!(m.open(some("far")), Opened::Waits);
        assert_eq!((m.open_name(), &m.opening), (Some("bolt"), &some("far")));
        assert_eq!(m.generation, drawn, "nothing drawn changed");
        // A newer opening replaces it, and what is open ends the wait.
        assert_eq!(m.open(some("farther")), Opened::Waits);
        assert_eq!(m.opening, some("farther"));
        assert_eq!(m.open(some("bolt")), Opened::Already);
        assert_eq!(m.opening, None);
        // It opens once its report is in, a failed one too.
        assert_eq!(m.open(some("far")), Opened::Waits);
        m.apply_part(&json!({"part": "far", "error": {"code": "io", "message": "no"}}));
        assert_eq!(m.open(some("far")), Opened::Now);
        assert_eq!((m.open_name(), &m.opening), (Some("far"), &None));
        // One that leaves the project as it waits is gone.
        assert_eq!(m.open(some("late")), Opened::Waits);
        m.remove_part("late");
        assert_eq!((&m.opening, &m.gone), (&None, &some("late")));
        assert_eq!(m.open_name(), Some("Whole project"));
    }

    /// #1027: the Properties tile's form is hidden while another part is
    /// shown, unless that part places the form's (an assembly's part).
    #[test]
    fn a_choice_is_hidden_while_another_part_is_shown() {
        let mut m = Model::default();
        for id in ["twkv", "ann-block", "bolt"] {
            m.apply_part(&json!({"part": id, "revision": "r", "features": []}));
        }
        m.apply_part(
            &json!({"part": "rig", "kind": "assembly", "revision": "r", "features": [
            {"id": "i", "type": "instance", "ok": true, "instance": {"part": "bolt"}}]}),
        );
        assert!(!m.choice_is_hidden("twkv"));
        m.focus = Some("twkv".into());
        assert!(!m.choice_is_hidden("twkv"));
        m.focus = Some("ann-block".into());
        assert!(m.choice_is_hidden("twkv"));
        m.focus = Some("rig".into());
        assert!(!m.choice_is_hidden("bolt"), "rig places bolt");
        assert!(m.choice_is_hidden("twkv"));
    }

    #[test]
    fn marks_follow_reports_and_answers() {
        let mut m = Model::default();
        let report = json!({"part": "frame", "kind": "assembly", "features": [
            {"id": "b1", "type": "instance", "ok": true, "hash": "x",
             "instance": {"part": "m6-bolt", "rev": {"label": "B", "project": "aa"}}}]});
        m.apply_part(&report);
        let placed = |m: &Model| m.parts["frame"].features[0].instance.clone().unwrap();
        assert_eq!(placed(&m).project.as_deref(), Some("aa"));
        assert_eq!(placed(&m).dependency.as_deref(), Some("aa"));
        let mut d = crate::core::deps::Deps::default();
        d.listed(&json!({"dependencies": [{"name": "fasteners", "project": "aa"}]}));
        d.outdated(&json!({"outdated": [{"assembly": "frame", "instance": "b1", "latest": "C"}]}));
        let g = m.generation;
        m.set_marks(d.marks());
        assert!(m.generation > g);
        assert_eq!(placed(&m).dependency.as_deref(), Some("fasteners"));
        assert_eq!(placed(&m).outdated.as_deref(), Some("C"));
        // A new report keeps the marks.
        m.apply_part(&report);
        assert_eq!(placed(&m).dependency.as_deref(), Some("fasteners"));
    }

    /// #2556: a report or marks the window has already change nothing, so
    /// nothing worked out from the model is worked out again; what is
    /// missing is still asked for, and any difference is taken.
    #[test]
    fn what_the_window_has_already_changes_nothing() {
        let mut m = Model::default();
        let (one, two) = (
            report(&[("a", Some("h1")), ("b", Some("h2"))]),
            report(&[("a", Some("h1")), ("b", Some("h3"))]),
        );
        let wanted = m.apply_part(&one);
        let part = wanted[0].0.clone();
        assert_eq!(wanted.len(), 2);
        let g = m.generation;
        assert_eq!(m.apply_part(&one), wanted, "still missing");
        m.set_marks(crate::core::deps::Marks::default());
        assert_eq!(m.generation, g);

        // A drag's preview ends with the next report, the same or not.
        let there = Pose::of([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        m.preview.insert((part.clone(), "a".into()), there);
        m.apply_part(&one);
        assert!(m.preview.is_empty() && m.generation > g);

        // A change, and a part that went and came back, are taken.
        let g = m.generation;
        m.apply_part(&two);
        assert!(m.generation > g);
        m.remove_part(&part);
        let g = m.generation;
        assert_eq!(m.apply_part(&two).len(), 2);
        assert!(m.generation > g);
    }

    /// A part of solids, each founded by one feature with its hash, or
    /// failed.
    fn report(hashes: &[(&str, Option<&str>)]) -> Value {
        let features: Vec<Value> = hashes
            .iter()
            .map(|(id, h)| match h {
                Some(h) => json!({"id": id, "type": "box", "ok": true, "hash": h, "solids": [id]}),
                None => json!({"id": id, "type": "torus", "ok": false, "solids": [id],
                               "error": {"code": "rebuild_failed"}}),
            })
            .collect();
        let solids: Vec<Value> = hashes
            .iter()
            .map(|(id, h)| match h {
                Some(h) => json!({"solid": id, "ok": true, "features": [id], "hash": h}),
                None => json!({"solid": id, "ok": false, "features": [id],
                               "error": {"code": "rebuild_failed"}}),
            })
            .collect();
        json!({"part": "p", "revision": "r", "features": features, "solids": solids})
    }

    fn body(feature: &str, hash: &str) -> WireBody {
        WireBody {
            feature: feature.into(),
            hash: hash.into(),
            mesh: Err(json!(null)),
        }
    }

    #[test]
    fn meshes_follow_the_bodies() {
        let mut m = Model::default();
        let want = m.apply_part(&report(&[("a", Some("1")), ("b", Some("2"))]));
        assert_eq!(want.len(), 2);
        assert!(m.take_mesh("p", body("a", "1")));
        assert!(m.take_mesh("p", body("b", "2")));
        // A stale mesh is refused.
        assert!(!m.take_mesh("p", body("a", "0")));
        // Only the changed body is wanted again; the failed one loses its mesh.
        let want = m.apply_part(&report(&[("a", Some("1")), ("b", None), ("c", Some("3"))]));
        assert_eq!(want, [("p".to_owned(), "c".to_owned())]);
        assert_eq!(m.meshes.len(), 1);
        assert_eq!(
            m.parts["p"].features[1].error,
            Some(json!({"code": "rebuild_failed"}))
        );
        assert_eq!(m.parts["p"].features[0].ty.as_deref(), Some("box"));
        assert_eq!(m.parts["p"].features[1].ty.as_deref(), Some("torus"));
        let g = m.generation;
        m.remove_part("p");
        assert!(m.meshes.is_empty() && m.parts.is_empty() && m.generation > g);
    }

    fn sketched(revision: &str, ok: bool) -> Value {
        let s = if ok {
            json!({"id": "s", "type": "sketch", "ok": true,
                   "sketch": {"state": "under", "dof": 3, "stale": false}})
        } else {
            json!({"id": "s", "type": "sketch", "ok": false, "error": {"code": "sketch_unsolved"}})
        };
        json!({"part": "p", "revision": revision, "features": [s,
               {"id": "e", "type": "extrude", "ok": true, "hash": "1", "uses": ["s"]}]})
    }

    fn drawing(revision: &str) -> Drawing {
        Drawing {
            revision: revision.into(),
            ..Drawing::default()
        }
    }

    #[test]
    fn sketches_follow_the_part_revision() {
        let mut m = Model::default();
        m.apply_part(&sketched("r1", true));
        let p = &m.parts["p"];
        assert_eq!(p.features[1].uses, ["s"]);
        assert_eq!(p.features[0].sketch.as_ref().unwrap().dof, 3);
        let key = ("p".to_owned(), "s".to_owned());
        assert_eq!(m.ask_sketches("p"), [(key.clone(), "r1".to_owned())]);
        // Asked once per revision.
        assert!(m.ask_sketches("p").is_empty());
        assert!(m.take_sketch(&key, drawing("r1")));
        m.sketch_answered(&key, "r1");
        assert!(m.ask_sketches("p").is_empty());
        // A new revision asks again, and the old drawing stays until the
        // new one comes; an answer from before the drawing kept is refused.
        m.apply_part(&sketched("r2", true));
        assert_eq!(m.ask_sketches("p").len(), 1);
        assert!(m.sketches.contains_key(&key));
        assert!(m.take_sketch(&key, drawing("r2")));
        assert!(!m.take_sketch(&key, drawing("r1")));
        // A sketch that fails is no longer drawn.
        m.apply_part(&sketched("r3", false));
        assert!(m.sketches.is_empty());
        assert!(m.ask_sketches("p").is_empty());
        assert!(!m.take_sketch(&key, drawing("r3")));
        m.apply_part(&sketched("r4", true));
        assert_eq!(m.clear_sketches(), ["p"]);
        assert_eq!(m.ask_sketches("p").len(), 1);
    }

    #[test]
    fn a_parts_instances_are_those_of_the_assembly_shown_at_any_depth() {
        let at = |path: &str, part: &str| {
            json!({"path": path, "part": part, "solids": [],
                   "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
        };
        let places = |id: &str, part: &str| {
            json!({"id": id, "type": "instance", "ok": true, "hash": "x",
                   "instance": {"part": part, "rev": "working"}})
        };
        let mut m = Model::default();
        m.apply_part(&json!({"part": "bolt", "revision": "r", "features": []}));
        m.apply_part(&json!({"part": "sub", "revision": "r", "kind": "assembly",
            "features": [places("b1", "bolt")], "occurrences": [at("b1", "bolt")]}));
        m.apply_part(&json!({"part": "top", "revision": "r", "kind": "assembly",
            "features": [places("s1", "sub"), places("s2", "sub"), places("b", "bolt"),
                {"id": "row", "type": "instance_pattern", "ok": true, "hash": "x",
                 "instance_pattern": {"copies": [{"copy": "row:1", "seed": "s2"}]}}],
            "occurrences": [at("s1/b1", "bolt"), at("s2/b1", "bolt"), at("b", "bolt")]}));
        m.focus = Some("top".to_owned());
        assert_eq!(
            m.instances_of("top", "bolt"),
            ["top/s1/b1", "top/s2/b1", "top/b"]
        );
        assert_eq!(m.instances_of("top", "sub"), ["top/s1", "top/s2"]);
        // An assembly that isn't on screen has nothing to light.
        assert!(m.instances_of("sub", "bolt").is_empty());
    }

    #[test]
    fn choosing_an_instance_frames_everything_it_places() {
        let occurrence = |path: &str| {
            json!({"path": path, "part": "bolt", "solids": [{"solid": "shank", "hash": "h"}],
                   "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
        };
        let mut m = Model::default();
        m.apply_part(&json!({"part": "top", "revision": "r", "kind": "assembly",
            "features": [{"id": "s1", "type": "instance", "ok": true, "hash": "x",
                          "instance": {"part": "sub", "rev": "working"}}],
            "occurrences": [occurrence("s1/b1"), occurrence("s1/b2"), occurrence("s10/b1"),
                            occurrence("row:1/s1/b1")]}));
        let keys = |m: &Model, f: &str| -> Vec<String> {
            m.framed(&("top".to_owned(), f.to_owned()))
                .into_iter()
                .map(|k| k.1)
                .collect()
        };
        assert_eq!(keys(&m, "s1"), ["s1/b1/shank", "s1/b2/shank"]);
        assert_eq!(keys(&m, "s1/b2"), ["s1/b2/shank"]);
        assert_eq!(keys(&m, "row"), ["row:1/s1/b1/shank"]);
        // An occurrence reference reaches the same bodies, by whole steps
        // only, and a face or a part reaches none.
        let reached =
            |r: &str| -> Vec<String> { m.occurrence_bodies(r).into_iter().map(|k| k.1).collect() };
        assert_eq!(reached("top/s1"), ["s1/b1/shank", "s1/b2/shank"]);
        assert_eq!(reached("top/row:1/s1/b1"), ["row:1/s1/b1/shank"]);
        assert!(reached("top/row").is_empty());
        assert!(reached("top/s1/b1/shank/0123").is_empty());
        // A part's feature frames the solid it shows in.
        m.apply_part(&json!({"part": "bolt", "revision": "r", "features": [
            {"id": "shank", "type": "cylinder", "ok": true, "hash": "1"}],
            "solids": [{"solid": "shank", "features": ["shank"], "hash": "1"}]}));
        assert_eq!(
            m.framed(&("bolt".to_owned(), "shank".to_owned())),
            [("bolt".to_owned(), "shank".to_owned())]
        );
    }

    #[test]
    fn a_solid_that_never_built_has_no_last_good_state() {
        let m = {
            let mut m = Model::default();
            m.apply_part(&report(&[("a", Some("1")), ("b", None)]));
            m
        };
        let p = &m.parts["p"];
        assert_eq!(p.solid("a").unwrap().failure(), None);
        assert_eq!(
            p.solid("b").unwrap().failure().as_deref(),
            Some("failed (rebuild_failed)")
        );
        // A later feature failed: the solid shows as its founder left it.
        let later = Solid {
            hash: Some("1".into()),
            ..p.solid("b").unwrap().clone()
        };
        assert_eq!(
            later.failure().as_deref(),
            Some("failed (rebuild_failed), showing its last good state")
        );
    }

    #[test]
    fn a_reference_import_reads_its_mode_and_faults() {
        let r = ImportInfo::from_json(&json!({
            "file": "imports/a.step", "blake3": "00", "body": 0, "mode": "reference",
            "reference": {"seams": 2, "poles": 0, "tolerance_m": 0.0,
                          "split_faces": [{"name": "aa", "step": "#7"}],
                          "dropped_faces": [], "unoriented": []}}));
        assert!(r.reference);
        assert_eq!(r.heal, [("poles".to_owned(), 0), ("seams".to_owned(), 2)]);
        assert_eq!(r.faults, [("split_faces".to_owned(), 1)]);
        assert_eq!(r.tolerance_text().as_deref(), Some("none raised"));
        // Written but not built: the mode alone.
        let w = ImportInfo::from_json(&json!({"file": "imports/a.step", "blake3": "00",
                                              "body": 0, "mode": "reference"}));
        assert!(w.reference && w.heal.is_empty() && w.faults.is_empty());
        // A solid, as before.
        let s = ImportInfo::from_json(&json!({"file": "imports/a.step", "blake3": "00",
                                              "body": 0, "heal": {"sewn": 1}}));
        assert!(!s.reference && s.faults.is_empty());
        assert_eq!(s.heal, [("sewn".to_owned(), 1)]);
    }

    #[test]
    fn the_flat_view_draws_and_levels_its_body_in_place_of_the_folded_one() {
        let wire = |hash: &str, x: f32| WireBody {
            feature: "plate".into(),
            hash: hash.into(),
            mesh: Ok(ryucad::mesh::WireMesh {
                origin: [0.0; 3],
                chord: 1e-5,
                angle: 0.5,
                positions: vec![[x, 0.0, 0.0]],
                corners: Vec::new(),
                triangles: Vec::new(),
                faces: Vec::new(),
                edges: Vec::new(),
                vertices: Vec::new(),
                faults: Vec::new(),
            }),
        };
        let mut m = Model::default();
        let want = m.apply_part(&json!({"part": "p", "revision": "r", "features": [
            {"id": "plate", "type": "base_flange", "ok": true, "solids": ["plate"], "hash": "fold"}],
            "solids": [{"solid": "plate", "features": ["plate"], "ok": true, "hash": "fold"}]}));
        m.ask(want);
        assert!(m.take_mesh("p", wire("fold", 1.0)));
        let key = ("p".to_owned(), "plate".to_owned());
        let drawn = |m: &Model| {
            m.drawn()
                .map(|(_, b, _)| b.hash.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(drawn(&m), ["fold"]);
        m.show_flat(Some((key.clone(), wire("flat", 2.0))));
        assert_eq!(drawn(&m), ["flat"]);
        assert_eq!(m.mesh_of(&key).unwrap().hash, "flat");
        // At every level, and no other level of it is asked for.
        assert_eq!(m.mesh_at(&key, Quality::Coarse).unwrap().hash, "flat");
        assert!(
            m.ask_levels(vec![(key.clone(), Quality::Coarse)])
                .is_empty()
        );
        // Folded again: the solid's own mesh, kept all along.
        m.show_flat(None);
        assert_eq!(drawn(&m), ["fold"]);
    }

    #[test]
    fn references_are_known_and_never_offered_to_act_on() {
        let mut m = Model::default();
        m.apply_part(&json!({"part": "p", "revision": "r", "features": [
            {"id": "base", "type": "box", "ok": true, "solids": ["base"], "hash": "h1"},
            {"id": "motor", "type": "import", "ok": true, "solids": ["motor"], "hash": "h2",
             "import": {"file": "imports/m.step", "blake3": "00", "body": 0, "mode": "reference"}},
            {"id": "bolt", "type": "import", "ok": true, "solids": ["bolt"], "hash": "h3",
             "import": {"file": "imports/b.step", "blake3": "00", "body": 0}}],
            "solids": [{"solid": "base", "features": ["base"], "ok": true, "hash": "h1"},
                       {"solid": "motor", "features": ["motor"], "ok": true, "hash": "h2",
                        "reference": true},
                       {"solid": "bolt", "features": ["bolt"], "ok": true, "hash": "h3"}]}));
        let p = &m.parts["p"];
        assert!(p.is_reference("motor"));
        assert!(!p.is_reference("bolt") && !p.is_reference("base"));
        assert_eq!(p.founders(), ["base", "motor", "bolt"]);
        assert_eq!(p.modellable(), ["base", "bolt"]);
    }

    #[test]
    fn an_imports_tolerance_reads_for_people() {
        let info = |t: Value| {
            ImportInfo::from_json(&json!({"file": "imports/a.step", "blake3": "00",
                                          "body": 0, "heal": {"sewn": 0, "tolerance_m": t}}))
        };
        assert_eq!(
            info(json!(0.0)).tolerance_text().as_deref(),
            Some("none raised")
        );
        assert_eq!(
            info(json!(1e-7)).tolerance_text().as_deref(),
            Some("1e-7 m")
        );
        assert_eq!(info(Value::Null).tolerance_text(), None);
    }

    #[test]
    fn a_rows_part_is_its_own_or_the_one_its_instance_places() {
        let mut m = Model::default();
        m.apply_part(&json!({
            "part": "frame", "revision": "r1", "kind": "assembly",
            "features": [
                {"id": "pin", "type": "instance", "ok": true, "hash": "x",
                 "instance": {"part": "p", "rev": "working"}},
                {"id": "b1", "type": "instance", "ok": true, "hash": "y",
                 "instance": {"part": "m6-bolt", "rev": {"label": "B", "project": "aa"}}}],
        }));
        m.listed.insert(
            "big".into(),
            Listed::from_json(&json!({"part": "big", "kind": "assembly"})),
        );
        assert_eq!(m.part_of_row("frame").as_deref(), Some("frame"));
        assert_eq!(m.part_of_row("big").as_deref(), Some("big"));
        assert_eq!(m.part_of_row("frame/pin").as_deref(), Some("p"));
        // Another project's part isn't this window's to show.
        assert_eq!(m.part_of_row("frame/b1"), None);
        assert_eq!(m.part_of_row("nothing"), None);
        assert_eq!(m.part_of_row("frame/nothing"), None);
    }

    #[test]
    fn a_body_opens_its_part_unless_it_is_open_or_another_projects() {
        let mut m = Model::default();
        let solid = |id: &str| json!([{"solid": id, "hash": id}]);
        m.apply_part(&json!({
            "part": "frame", "revision": "r1", "kind": "assembly", "features": [],
            "occurrences": [
                {"path": "s1/pin", "part": "p", "rev": "working", "solids": solid("b")},
                {"path": "bolt", "part": "p", "rev": {"label": "B", "project": "aa"},
                 "solids": solid("b")}],
        }));
        m.apply_part(&report(&[("b", Some("1"))]));
        let key = |p: &str, s: &str| (p.to_owned(), s.to_owned());
        assert_eq!(m.opens(&key("frame", "s1/pin/b")).as_deref(), Some("p"));
        // Another project's part of the same name isn't this one's.
        assert_eq!(m.opens(&key("frame", "bolt/b")), None);
        // A part's own body opens it from a view of several, not of itself.
        m.focus = Some("p".into());
        assert_eq!(m.opens(&key("p", "b")), None);
        m.focus = None;
        m.model_parts = vec!["p".into(), "q".into()];
        assert_eq!(m.opens(&key("p", "b")).as_deref(), Some("p"));
        assert_eq!(m.opens(&key("gone", "b")), None);
    }

    #[test]
    fn a_mates_frames_show_only_with_its_assembly() {
        let mut m = Model::default();
        m.apply_part(&report(&[("a", Some("1"))]));
        m.apply_part(&json!({
            "part": "frame", "revision": "r1", "kind": "assembly",
            "features": [
                {"id": "pin", "type": "instance", "ok": true, "hash": "x",
                 "instance": {"part": "p", "rev": "working"}},
                {"id": "m1", "type": "mate", "ok": true, "hash": "y",
                 "mate": {"state": "well", "form": "fastened", "a": "frame/pin", "b": "frame/pin",
                          "frames": {"a": {"origin_m": [0.02, 0.01, 0.005], "z": [0, 0, 1], "x": [1, 0, 0]},
                                     "b": {"origin_m": [0.02, 0.01, 0.005], "z": [0, 0, 1], "x": [1, 0, 0]}}}}],
        }));
        let mate = ("frame".to_owned(), "m1".to_owned());
        // The project's model is the assembly: its mate's frames show.
        assert_eq!(m.shown(), ["frame"]);
        assert!(m.mate_frames(&mate).is_some());
        // Another part shown: they don't, at its origin or anywhere.
        m.focus = Some("p".to_owned());
        assert_eq!(m.mate_frames(&mate), None);
        m.focus = Some("frame".to_owned());
        assert!(m.mate_frames(&mate).is_some());
    }

    #[test]
    fn only_the_shown_parts_sketches_are_drawn() {
        let part = |id: &str| {
            let mut v = sketched("r1", true);
            v["part"] = json!(id);
            v
        };
        let mut m = Model::default();
        for id in ["p", "q"] {
            m.apply_part(&part(id));
            let key = (id.to_owned(), "s".to_owned());
            assert!(m.take_sketch(&key, drawing("r1")));
        }
        let drawn =
            |m: &Model| -> Vec<String> { m.drawn_sketches().map(|(k, _)| k.0.clone()).collect() };
        assert_eq!(drawn(&m), ["p", "q"]);
        m.focus = Some("q".to_owned());
        assert_eq!(drawn(&m), ["q"]);
        // The project's model is its one root assembly, which holds no
        // sketch: none is drawn, wherever its parts are placed.
        m.focus = None;
        m.apply_part(
            &json!({"part": "asm", "revision": "r", "kind": "assembly", "features": [
            {"id": "a", "type": "instance", "ok": true, "hash": "x",
             "instance": {"part": "p", "rev": "working"}},
            {"id": "b", "type": "instance", "ok": true, "hash": "y",
             "instance": {"part": "q", "rev": "working"}}]}),
        );
        assert_eq!(m.shown(), ["asm"]);
        assert_eq!(drawn(&m), Vec::<String>::new());
    }

    #[test]
    fn an_assembly_reports_its_mates_freedom_and_copies() {
        let n = "0123456789abcdef0123456789abcdef";
        let v = serde_json::json!({
            "part": "frame", "revision": "r1", "kind": "assembly",
            "solve": {"state": "under", "dof": 1, "converged": true, "stale": false},
            "features": [
                {"id": "pin", "type": "instance", "ok": true, "hash": "x",
                 "instance": {"part": "bolt", "rev": "working",
                              "solve": {"state": "under", "dof": 1}}},
                {"id": "m1", "type": "mate", "ok": true, "hash": "y",
                 "mate": {"state": "redundant", "form": "revolute",
                          "a": format!("frame/base/slab/{n}"), "b": "frame/ring:2/pin",
                          "frames": {"a": {"origin_m": [0.02, 0.01, 0.005], "z": [0, 0, 1], "x": [1, 0, 0]},
                                     "b": {"origin_m": [0.02, 0.01, 0.005], "z": [0, 0, -1], "x": [0, 1, 0]}}}},
                {"id": "ring", "type": "instance_pattern", "ok": true, "hash": "z",
                 "copies": [{"copy": "ring:1", "seed": "pin"}, {"copy": "ring:2", "seed": "pin"}]},
            ],
            "occurrences": [{"path": "ring:1/pin", "part": "bolt",
                             "solids": [{"solid": "shank", "hash": "h"}],
                             "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}],
        });
        let p = Part::from_report(&v);
        assert_eq!(
            p.features[0].instance.as_ref().unwrap().solve,
            Some(("under".into(), 1))
        );
        let m = p.features[1].mate.as_ref().unwrap();
        assert_eq!(
            (m.form.as_str(), m.state.as_deref()),
            ("revolute", Some("redundant"))
        );
        assert_eq!(MateInfo::path_of(&m.a), "base");
        assert_eq!(MateInfo::path_of(&m.b), "ring:2/pin");
        assert_eq!(
            MateInfo::face_of(&m.a),
            Some(("base/slab".into(), n.into()))
        );
        assert_eq!(MateInfo::face_of(&m.b), None);
        // Both connectors' frames as solved; b turned over.
        let [fa, fb] = m.frames.unwrap();
        assert_eq!(fa.origin, [0.02, 0.01, 0.005]);
        assert_eq!(fb.z, [0.0, 0.0, -1.0]);
        assert_eq!(fb.y, [1.0, 0.0, 0.0], "z × x");
        let axes = fa.axes(0.01);
        assert_eq!(axes[0], [0.03, 0.01, 0.005]);
        assert_eq!(axes[2], [0.02, 0.01, 0.015]);
        assert_eq!(p.features[2].copies, ["ring:1/pin", "ring:2/pin"]);
        assert_eq!(p.solve.as_ref().unwrap().dof, 1);
        // A copy's solids are under the pattern that places it.
        assert_eq!(p.solids[0].features, ["ring"]);
    }

    #[test]
    fn a_body_is_asked_for_once_per_hash() {
        let mut m = Model::default();
        let want = m.apply_part(&report(&[("a", Some("1"))]));
        assert_eq!(m.ask(want).len(), 1);
        // More reports before the answer: nothing new is asked for.
        let want = m.apply_part(&report(&[("a", Some("1")), ("b", Some("2"))]));
        let asked = m.ask(want);
        assert_eq!(asked, [(("p".to_owned(), "b".to_owned()), "2".to_owned())]);
        // A body that changed while asked for is asked for again.
        let want = m.apply_part(&report(&[("a", Some("3")), ("b", Some("2"))]));
        let asked = m.ask(want);
        assert_eq!(asked, [(("p".to_owned(), "a".to_owned()), "3".to_owned())]);
        // The stale answer leaves the newer question open.
        let a = ("p".to_owned(), "a".to_owned());
        assert!(!m.take_mesh("p", body("a", "1")));
        m.answered(&a, "1");
        assert!(m.ask(vec![a.clone()]).is_empty());
        // An answer that brought nothing lets the next report ask again.
        m.answered(&a, "3");
        assert_eq!(m.ask(vec![a]).len(), 1);
    }

    fn assembly() -> Value {
        json!({"part": "frame", "revision": "r", "kind": "assembly",
               "features": [
                   {"id": "b1", "type": "instance", "ok": true, "hash": "x",
                    "instance": {"part": "bolt", "rev": "working", "fixed": true}},
                   {"id": "b2", "type": "instance", "ok": true, "hash": "y",
                    "instance": {"part": "bolt", "rev": {"label": "B"}}}],
               "solids": [],
               "occurrences": [
                   {"path": "b1", "part": "bolt", "solids": [{"solid": "s", "hash": "1"}],
                    "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}},
                   {"path": "b2", "part": "bolt", "solids": [{"solid": "s", "hash": "1"}],
                    "pose": {"origin_m": [1, 0, 0], "z": [0, 0, 1], "x": [0, 1, 0]}}]})
    }

    /// #1661: an inserted solid's key holds `/` (`<insert>/<source
    /// key>`, deeper for nested inserts), so an occurrence's key splits
    /// where the occurrence's path ends, not at its last `/`.
    #[test]
    fn a_nested_inserts_key_splits_at_its_occurrence() {
        let o = |path: &str, solid: &str, x: f64| {
            json!({"path": path, "part": "c", "solids": [{"solid": solid, "hash": path}],
                   "pose": {"origin_m": [x, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
        };
        let mut m = Model::default();
        m.apply_part(&json!({"part": "d", "revision": "r", "kind": "assembly",
            "features": [], "solids": [], "occurrences": [
                o("base/c1", "brkt/b/blade", 1.0), o("c2", "ib/ia/blk", 2.0),
                o("a1", "blk", 3.0),
                // A path that is a key's prefix elsewhere: `x` with solid
                // `y/z` beside `x/y` with solid `z`.
                o("x", "y/z", 4.0), o("x/y", "w", 5.0)]}));
        let p = &m.parts["d"];
        fn split<'a>(p: &'a Part, k: &'a str) -> Option<(&'a str, &'a str)> {
            p.split_key(k).map(|(o, s)| (o.path.as_str(), s))
        }
        let split = |k| split(p, k);
        assert_eq!(
            split("base/c1/brkt/b/blade"),
            Some(("base/c1", "brkt/b/blade"))
        );
        assert_eq!(split("c2/ib/ia/blk"), Some(("c2", "ib/ia/blk")));
        assert_eq!(split("a1/blk"), Some(("a1", "blk")));
        assert_eq!(split("x/y/z"), Some(("x", "y/z")));
        assert_eq!(split("x/y/w"), Some(("x/y", "w")));
        assert_eq!(split("nope/blk"), None);
        assert_eq!(p.path_of("base/c1/brkt/b/blade"), Some("base/c1"));
        assert_eq!(
            p.path_of("nope/q/blk"),
            Some("nope/q"),
            "unknown: its last `/`"
        );
        let k = |s: &str| ("d".to_owned(), s.to_owned());
        assert_eq!(m.pose(&k("base/c1/brkt/b/blade")).origin, [1.0, 0.0, 0.0]);
        assert_eq!(m.pose(&k("c2/ib/ia/blk")).origin, [2.0, 0.0, 0.0]);
        assert_eq!(m.leaf(&k("base/c1/brkt/b/blade")), "d/base/c1");
        assert_eq!(m.on_of(&k("c2/ib/ia/blk")), "d/c2");
        assert_eq!(m.occurrence_bodies("d/base"), [k("base/c1/brkt/b/blade")]);
    }

    #[test]
    fn sheets_are_known_in_parts_and_occurrences() {
        let mut m = Model::default();
        m.apply_part(&json!({"part": "skin", "revision": "r", "features": [
            {"id": "w", "type": "extrude", "ok": true, "hash": "h", "solids": ["w"]},
            {"id": "b", "type": "box", "ok": true, "hash": "k", "solids": ["b"]}],
            "solids": [
                {"solid": "w", "ok": true, "features": ["w"], "hash": "h",
                 "kind": "sheet", "boundaries": 1, "closed": false},
                {"solid": "b", "ok": true, "features": ["b"], "hash": "k", "kind": "solid"},
                {"solid": "r", "ok": true, "features": ["r"], "hash": "q",
                 "kind": "sheet", "boundaries": 0, "closed": true, "reference": true}]}));
        let skin = &m.parts["skin"];
        assert_eq!(
            (
                skin.solid("w").unwrap().sheet,
                skin.solid("w").unwrap().boundaries
            ),
            (true, Some(1))
        );
        assert!(!skin.solid("b").unwrap().sheet);
        assert!(
            !skin.solid("r").unwrap().sheet,
            "a reference import isn't drawn as a sheet"
        );
        assert!(m.is_sheet(&("skin".into(), "w".into())));
        assert!(!m.is_sheet(&("skin".into(), "b".into())));
        // An assembly's occurrence of it: its sheet says so, by path.
        let mut v = assembly();
        v["occurrences"][0]["solids"] = json!([{"solid": "w", "hash": "h", "kind": "sheet"}]);
        m.apply_part(&v);
        assert!(m.is_sheet(&("frame".into(), "b1/w".into())));
        assert!(!m.is_sheet(&("frame".into(), "b2/s".into())));
        assert!(!m.is_sheet(&("nowhere".into(), "w".into())));
    }

    #[test]
    fn an_instance_pinned_to_an_obsolete_label_says_so() {
        // #140: the rebuild report's pin says the label is obsolete.
        let mut v = assembly();
        v["features"][1]["instance"]["pin"] = json!({"official": true, "obsolete": true});
        let mut m = Model::default();
        m.apply_part(&report(&[("s", Some("1"))]));
        m.apply_part(&v);
        let b2 = &m.parts["frame"].features[1];
        assert_eq!(b2.instance.as_ref().unwrap().rev, "label B obsolete");
        let row = crate::ui::tiles::tree::row_text(b2, 0, 0);
        assert!(row.contains("bolt @ label B obsolete"), "{row}");
    }

    #[test]
    fn an_assemblys_solids_are_its_occurrences_placed() {
        let mut m = Model::default();
        m.apply_part(&report(&[("s", Some("1"))]));
        let want = m.apply_part(&assembly());
        let frame = &m.parts["frame"];
        assert!(frame.assembly);
        assert_eq!(frame.features[1].instance.as_ref().unwrap().rev, "label B");
        assert!(frame.features[0].instance.as_ref().unwrap().fixed);
        assert_eq!(want.len(), 2);
        assert_eq!(frame.solids[1].id, "b2/s");
        assert_eq!(frame.solids[1].features, ["b2"]);
        // #96: an occurrence's solid says the part placed and its type.
        let mut bolt = report(&[("s", Some("1"))]);
        bolt["part"] = json!("bolt");
        m.apply_part(&bolt);
        assert_eq!(m.source("frame", "b2/s"), "bolt, box");
        assert_eq!(m.source("p", "s"), "box");
        assert_eq!(m.source("frame", "b9/s"), "");
        assert_eq!(
            m.solid_of(&("frame".into(), "b2".into())),
            Some(("frame".into(), "b2/s".into()))
        );
        // A mesh comes in the part's frame, and every key showing its
        // body shares it; b2 draws it turned a quarter about z and 1 m
        // along x.
        let mesh = ryucad::mesh::WireMesh {
            origin: [0.5, 0.0, 0.0],
            chord: 0.0,
            angle: 0.0,
            positions: vec![[1.0, 0.0, 0.0]],
            corners: vec![(0, [1.0, 0.0, 0.0])],
            triangles: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
            faults: Vec::new(),
        };
        let wire = WireBody {
            feature: "b2/s".into(),
            hash: "1".into(),
            mesh: Ok(mesh),
        };
        // Asked for once, for all three keys showing body 1.
        assert_eq!(m.ask(want).len(), 1);
        let (rev, generation) = (m.tree_rev(), m.generation);
        assert!(m.take_mesh("frame", wire.clone()));
        let key = |p: &str, s: &str| (p.to_owned(), s.to_owned());
        // A first mesh, whole, changes no row of the tree (#2474); it is
        // what came since.
        assert_eq!((m.tree_rev(), m.generation), (rev, generation + 1));
        let came: Vec<_> = m.arrived(generation).unwrap().collect();
        let shows = [
            key("bolt", "s"),
            key("frame", "b1/s"),
            key("frame", "b2/s"),
            key("p", "s"),
        ];
        assert_eq!(came, shows.iter().collect::<Vec<_>>());
        assert!(m.arrived(generation + 1).is_none(), "nothing since");
        assert!(m.arrived(generation - 1).is_none(), "more than meshes");
        let shared = &m.meshes[&key("frame", "b2/s")];
        assert!(Arc::ptr_eq(shared, &m.meshes[&key("frame", "b1/s")]));
        assert!(Arc::ptr_eq(shared, &m.meshes[&key("p", "s")]));
        assert_eq!(shared.mesh.as_ref().unwrap().origin, [0.5, 0.0, 0.0]);
        let pose = m.pose(&key("frame", "b2/s"));
        assert_eq!(pose.apply([1.5, 0.0, 0.0]), [1.0, 1.5, 0.0]);
        assert_eq!(pose.turn([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);
        assert_eq!(pose.unapply([1.0, 1.5, 0.0]), [1.5, 0.0, 0.0]);
        assert_eq!(m.pose(&key("p", "s")), Pose::IDENTITY);
        // Faces its mesh left out are said once for all that show it, by a
        // part's own solid; a whole mesh of it takes that back (#2419).
        assert!(m.missing_faces().is_empty());
        let mut holed = wire.clone();
        holed.mesh.as_mut().unwrap().faults = vec![([0; 16], "BadDomain".into()); 2];
        assert!(m.take_mesh("frame", holed.clone()));
        assert_eq!(m.missing_faces(), [(&key("bolt", "s"), 2)]);
        // The tree's rows say what was left out, and that it came back.
        assert_eq!(m.tree_rev(), rev + 1);
        assert!(m.take_mesh("frame", wire.clone()));
        assert!(m.missing_faces().is_empty());
        assert_eq!(m.tree_rev(), rev + 2);
        // So does dropping every mesh.
        assert!(m.take_mesh("frame", holed.clone()));
        m.clear_meshes();
        assert!(m.missing_faces().is_empty());
        assert!(m.take_mesh("frame", wire.clone()));
        // A stale body is refused.
        let mut stale = wire;
        stale.hash = "0".into();
        assert!(!m.take_mesh("frame", stale));
        // A move keeps the mesh: only the pose changes.
        let mut moved = assembly();
        moved["occurrences"][1]["pose"]["origin_m"] = json!([2, 0, 0]);
        assert!(m.apply_part(&moved).is_empty());
        assert_eq!(m.pose(&key("frame", "b2/s")).origin, [2.0, 0.0, 0.0]);
        // The frame is the one root, so it is drawn and the bolt isn't; a
        // focus shows the bolt.
        assert_eq!(m.shown(), ["frame"]);
        assert_eq!(m.drawn().count(), 2);
        m.focus = Some("p".into());
        assert_eq!(m.shown(), ["p"]);
        assert_eq!(
            m.drawn().map(|(k, ..)| k.1.clone()).collect::<Vec<_>>(),
            ["s"]
        );
        // The occurrence names a holed body once its part isn't loaded, and
        // nothing does once nothing shows it.
        assert!(m.take_mesh("p", {
            holed.feature = "s".into();
            holed
        }));
        m.remove_part("p");
        m.remove_part("bolt");
        assert_eq!(m.missing_faces(), [(&key("frame", "b1/s"), 2)]);
        m.remove_part("frame");
        assert!(m.missing_faces().is_empty());
    }

    #[test]
    fn what_came_and_was_taken_is_let_go() {
        // #2474: the keys of the meshes a picker took aren't kept for the
        // rest of the session.
        let mut m = Model::default();
        m.apply_part(&report(&[("s", Some("1"))]));
        let body = || WireBody {
            feature: "s".into(),
            hash: "1".into(),
            mesh: Err("none".into()),
        };
        let mut seen = m.generation;
        for batch in 1..=4 {
            for _ in 0..batch {
                assert!(m.take_mesh("p", body()));
            }
            // All that came since, and no more than one batch before it.
            assert_eq!(m.arrived(seen).unwrap().count(), batch);
            assert!(m.arrivals.len() < 2 * batch, "{}", m.arrivals.len());
            // Asked again from before, it is still there.
            assert_eq!(m.arrived(seen).unwrap().count(), batch);
            seen = m.generation;
            assert!(m.arrived(seen).is_none(), "nothing since");
        }
        // What was let go isn't said to have come: a new picker is made.
        assert!(m.take_mesh("p", body()));
        assert_eq!(m.arrivals.len(), 1);
        assert!(m.arrived(seen - 1).is_none());
    }

    #[test]
    fn an_explode_moves_occurrences_where_they_are_drawn() {
        let mut m = Model::default();
        m.apply_part(&report(&[("s", Some("1"))]));
        let want = m.apply_part(&assembly());
        m.ask(want);
        let mesh = ryucad::mesh::WireMesh {
            origin: [0.0; 3],
            chord: 0.0,
            angle: 0.0,
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            corners: vec![(0, [1.0, 0.0, 0.0])],
            triangles: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
            faults: Vec::new(),
        };
        m.take_mesh(
            "frame",
            WireBody {
                feature: "b2/s".into(),
                hash: "1".into(),
                mesh: Ok(mesh),
            },
        );
        let key = ("frame".to_owned(), "b2/s".to_owned());
        let before = m.pose(&key);
        let lift = ryucad::explode::offsets(
            &[ryucad::explode::Step {
                occurrences: vec!["b2".into()],
                translate_m: [0.0, 0.0, 0.5],
                rotate: None,
                centre_m: [0.0; 3],
            }],
            1.0,
        );
        let picker = crate::core::pick::Picker::of(&m, false);
        let (g, poses) = (m.generation, m.poses);
        assert!(m.explode(Some(("frame".into(), lift.clone()))));
        // Only where it sits moved: the tree and its tiles keep their rows,
        // the picker is re-posed (#1515).
        assert_eq!((m.generation, m.poses), (g, poses + 1));
        assert!(!m.explode(Some(("frame".into(), lift))), "no change");
        assert_eq!(m.poses, poses + 1);
        let mut picker = picker;
        // Debug builds check it against a fresh picker as it goes.
        picker.repose(&m, false);
        assert_eq!(picker.poses, m.poses);
        assert_eq!(
            picker.bounds(),
            crate::core::pick::Picker::of(&m, false).bounds()
        );
        let after = m.pose(&key);
        assert_eq!(
            after.origin,
            [before.origin[0], before.origin[1], before.origin[2] + 0.5]
        );
        assert_eq!(after.x, before.x);
        // Its trail starts at its box's middle where its assembly puts it.
        let middles = m.middles("frame");
        let mid = before.apply([0.5, 0.0, 0.0]);
        assert_eq!(middles["b2"], mid);
        assert!(m.explode(None));
        assert_eq!(m.pose(&key), before);
    }

    #[test]
    fn a_drag_moves_what_its_instance_places_and_says_what_cant_move() {
        let mut m = Model::default();
        let mut a = assembly();
        // b2 free, with a pose of its own; a copy of it under a pattern.
        a["features"][1]["instance"]["pose"] =
            json!({"origin_m": [1, 0, 0], "z": [0, 0, 1], "x": [0, 1, 0]});
        a["occurrences"].as_array_mut().unwrap().push(
            json!({"path": "ring:1/b2", "part": "bolt", "solids": [{"solid": "s", "hash": "1"}],
                         "pose": {"origin_m": [3, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}),
        );
        m.apply_part(&a);
        let key = |s: &str| ("frame".to_owned(), s.to_owned());
        assert_eq!(m.movable(&key("b2/s")), Ok(("frame".into(), "b2".into())));
        assert!(
            m.movable(&key("b1/s"))
                .unwrap_err()
                .starts_with("b1 is fixed")
        );
        assert!(m.movable(&key("ring:1/b2/s")).unwrap_err().contains("copy"));
        assert!(m.movable(&("p".into(), "s".into())).is_err());
        // Dragged 2 m along y: its occurrence goes with it, turned as it was.
        m.preview.insert(
            ("frame".into(), "b2".into()),
            Pose::of([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        );
        let p = m.pose(&key("b2/s"));
        assert_eq!(p.origin, [1.0, 2.0, 0.0]);
        assert_eq!(p.x, [0.0, 1.0, 0.0]);
        assert_eq!(m.pose(&key("b1/s")).origin, [0.0; 3], "others stay");
        // Its assembly's next report ends the preview.
        m.apply_part(&a);
        assert!(m.preview.is_empty());
        assert_eq!(m.pose(&key("b2/s")).origin, [1.0, 0.0, 0.0]);
    }
}
