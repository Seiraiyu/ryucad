//! An Altium board mapped onto 11.A's import model: its stackup and
//! copper layers, outline, placements, footprints taken back from the
//! board, tracks, arcs, vias, pours (planes and split planes among
//! them), keepouts, rules and models.
//!
//! Written from AltiumSharp's `PcbDocReader.cs`, `PcbBoardOutline.cs`,
//! `PcbVia.cs`, `PcbRule*.cs` and `PcbModel.cs` (MIT) and Altium's query
//! documentation, and from the pinned projects' boards, which corrected
//! AltiumSharp where they disagree (copper ids below).

use super::pcb::{self, PcbDoc};
use super::records::Props;
use super::units::{self, Rounding};
use crate::board::file::CopperLayer;
use crate::board::stackup::{StackLayer, Stackup};
use crate::error::{Code, Error};
use crate::import::model::{Key, Note};
use std::collections::BTreeMap;

/// The board's copper, top to bottom, by the u8 id primitives use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layers {
    /// u8 layer id → ryueda's layer.
    pub copper: BTreeMap<u8, CopperLayer>,
    /// Plane ids (39–54) → their net (`PLANE<n>NETNAME`, `None` for no
    /// net, `Some("(Multiple Nets)")` as written) and pullback (nm).
    pub planes: BTreeMap<u8, (Option<String>, i64)>,
    pub stackup: Option<Stackup>,
}

/// A length key of the board, raw units.
fn raw(p: &Props, key: &str) -> Option<i64> {
    p.get(key).and_then(pcb::length)
}

/// A thickness in nm, or `default`.
fn thick(p: &Props, key: &str, default: i64, r: &mut Rounding) -> i64 {
    raw(p, key)
        .map(|v| units::nm(v, r))
        .filter(|v| *v > 0)
        .unwrap_or(default)
}

/// A dielectric sublayer: thickness, material, εr, loss tangent.
type Sub = (i64, Option<String>, Option<f64>, Option<f64>);

/// A dielectric between two copper layers: `(thickness, material, εr,
/// loss)` per sublayer, merged as 11.A merges KiCad's (εr and loss
/// weighted by thickness).
fn dielectric(subs: &[Sub]) -> StackLayer {
    let t: i64 = subs.iter().map(|s| s.0).sum();
    let weighted = |f: fn(&Sub) -> Option<f64>| {
        if t <= 0 || subs.iter().any(|s| f(s).is_none()) {
            return None;
        }
        let sum: f64 = subs.iter().map(|s| f(s).unwrap_or(0.0) * s.0 as f64).sum();
        Some((sum / t as f64 * 1e6).round_ties_even() as i64)
    };
    StackLayer::Dielectric {
        thickness_nm: t,
        material: subs.iter().find_map(|s| s.1.clone()),
        er_ppm: weighted(|s| s.2),
        loss_ppm: weighted(|s| s.3),
    }
}

/// The material named, trimmed (legacy values end in a CR).
fn material(p: &Props, key: &str) -> Option<String> {
    p.get(key)
        .map(|m| m.trim().to_owned())
        .filter(|m| !m.is_empty())
}

/// The board's copper, stackup and planes. The u8 id of a signal layer
/// is the low word of its V9 `LAYERID` (`0xFFFF` the bottom's, 32), a
/// plane's 38 plus its number, never its place in the stack: titan's
/// mids are 1, 4, 2, 5, 3 (observed; AltiumSharp numbers by place).
/// Order is the `V9_STACK_LAYER<k>` order, or in files without V9 keys
/// the `LAYER<n>NEXT` chain from 1.
pub fn layers(
    board: &Props,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) -> Result<Layers, Error> {
    let bad = |m: String| {
        Error::new(Code::ImportUnreadable, format!("{source}: {m}"))
            .with("path", source)
            .with("stream", "Board6/Data")
            .with("reason", "stack")
    };
    // The legacy chain.
    let mut chain: Vec<u8> = Vec::new();
    let mut n: i64 = 1;
    while (1..=82).contains(&n) {
        let id = u8::try_from(n).expect("1 to 82");
        if chain.contains(&id) {
            return Err(bad(format!("layer {n}'s chain goes round in a loop")));
        }
        chain.push(id);
        if id == 32 {
            break;
        }
        n = board.int(&format!("LAYER{n}NEXT"));
    }
    // The V9 stack.
    let mut v9: Vec<(u8, usize)> = Vec::new();
    let mut k = 0;
    while board.get(&format!("V9_STACK_LAYER{k}_NAME")).is_some() {
        let id = board.int(&format!("V9_STACK_LAYER{k}_LAYERID"));
        let (kind, low) = ((id >> 16) & 0xFFFF, id & 0xFFFF);
        let u = match kind {
            0x0100 => Some(if low == 0xFFFF { 32 } else { low }),
            0x0101 => Some(38 + low),
            _ => None,
        };
        if let Some(u) = u {
            v9.push((
                u8::try_from(u)
                    .map_err(|_| bad(format!("layer id {id} isn't one primitives use")))?,
                k,
            ));
        }
        k += 1;
    }
    let order: Vec<u8> = if v9.is_empty() {
        chain.clone()
    } else {
        let ids: Vec<u8> = v9.iter().map(|x| x.0).collect();
        if chain.len() > 1 && chain != ids {
            return Err(bad(format!(
                "the stack's copper ({ids:?}) and the layer chain ({chain:?}) disagree"
            )));
        }
        ids
    };
    if order.len() < 2 || order.last() != Some(&32) {
        return Err(bad(
            "the board's copper doesn't run from top to bottom".into()
        ));
    }
    if order.len() > crate::board::stackup::MAX_COPPER {
        return Err(Error::new(
            Code::ImportUnsupported,
            format!(
                "{source}: {} copper layers, more than ryueda holds",
                order.len()
            ),
        )
        .with("path", source)
        .with("reason", "stack"));
    }
    let mut out = Layers::default();
    let last = order.len() - 1;
    for (i, &id) in order.iter().enumerate() {
        let l = if i == 0 {
            CopperLayer::Top
        } else if i == last {
            CopperLayer::Bottom
        } else {
            CopperLayer::Inner(u8::try_from(i).expect("at most 32"))
        };
        out.copper.insert(id, l);
        if (39..=54).contains(&id) {
            let n = id - 38;
            let net = board
                .get(&format!("PLANE{n}NETNAME"))
                .map(str::trim)
                .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("(No Net)"))
                .map(str::to_owned);
            let pullback = raw(board, &format!("PLANE{n}PULLBACK"))
                .map(|v| units::nm(v, r))
                .unwrap_or(0);
            out.planes.insert(id, (net, pullback));
        }
    }
    // The stackup.
    let mut layers: Vec<StackLayer> = Vec::new();
    if v9.is_empty() {
        for (i, &id) in order.iter().enumerate() {
            layers.push(StackLayer::Copper {
                thickness_nm: thick(board, &format!("LAYER{id}COPTHICK"), 35_000, r),
            });
            if i < last {
                let t = thick(board, &format!("LAYER{id}DIELHEIGHT"), 0, r);
                layers.push(dielectric(&[(
                    t,
                    material(board, &format!("LAYER{id}DIELMATERIAL")),
                    board
                        .get(&format!("LAYER{id}DIELCONST"))
                        .and_then(pcb::real),
                    None,
                )]));
            }
        }
        if order.len() > 2 {
            notes.push(
                Note::warning(
                    Code::ImportStackupGuessed,
                    source,
                    "stackup",
                    "a board without V9 stack keys: each copper layer's dielectric below it as one, stacked dielectrics summed",
                )
                .with("reason", "legacy_dielectrics")
                .with("copper", order.len()),
            );
        }
    } else {
        let first = v9[0].1;
        let end = v9[last].1;
        let mut subs = Vec::new();
        for k in first..=end {
            let key = |s: &str| format!("V9_STACK_LAYER{k}_{s}");
            if let Some(&(id, _)) = v9.iter().find(|x| x.1 == k) {
                if !subs.is_empty() {
                    layers.push(dielectric(&subs));
                    subs.clear();
                }
                let _ = id;
                layers.push(StackLayer::Copper {
                    thickness_nm: thick(board, &key("COPTHICK"), 35_000, r),
                });
            } else if matches!(board.int(&key("DIELTYPE")), 1 | 2) {
                subs.push((
                    thick(board, &key("DIELHEIGHT"), 0, r),
                    material(board, &key("DIELMATERIAL")),
                    board.get(&key("DIELCONST")).and_then(pcb::real),
                    board.get(&key("DIELLOSSTANGENT")).and_then(pcb::real),
                ));
            }
        }
    }
    let s = Stackup { layers };
    if crate::board::stackup::judge(&s).is_empty() {
        out.stackup = Some(s);
    } else if order.len() > 2 {
        notes.push(
            Note::warning(
                Code::ImportStackupGuessed,
                source,
                "stackup",
                "the board's stack doesn't make a stackup ryueda holds (a dielectric missing between copper): an even one",
            )
            .with("copper", order.len()),
        );
    }
    Ok(out)
}

/// A vertex of an outline: a point, and when the edge from it to the
/// next is an arc, the arc's centre, radius and counterclockwise span
/// (degrees), in raw units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub at: [i64; 2],
    pub arc: Option<([i64; 2], i64, f64, f64)>,
}

/// The point on a circle at `deg` degrees, through `ryu_math` (the same
/// bits everywhere), raw units.
fn on_circle(c: [i64; 2], r: i64, deg: f64) -> [i64; 2] {
    let t = deg.to_radians();
    [
        c[0] + (r as f64 * ryu_math::cos(t)).round_ties_even() as i64,
        c[1] + (r as f64 * ryu_math::sin(t)).round_ties_even() as i64,
    ]
}

/// A closed vertex list (the last vertex the first again, or not) as a
/// contour in nm. An arc's middle is the middle of its span
/// [`start`, `end`] counterclockwise, whichever way the outline runs it
/// (AltiumSharp `PcbBoardOutline.cs` 223–257: the end a vertex sits at
/// gives the direction; the middle is the same either way).
pub fn contour_of(edges: &[Edge], r: &mut Rounding) -> Option<crate::board::file::Contour> {
    use crate::board::file::{Contour, Op};
    let mut v: Vec<Edge> = edges.to_vec();
    if v.len() > 1 && v.last().map(|e| e.at) == v.first().map(|e| e.at) {
        v.pop();
    }
    if v.is_empty() {
        return None;
    }
    let nm = |p: [i64; 2], r: &mut Rounding| [units::nm(p[0], r), units::nm(p[1], r)];
    let start = nm(v[0].at, r);
    let mut ops = Vec::new();
    for i in 0..v.len() {
        let to = nm(v[(i + 1) % v.len()].at, r);
        match v[i].arc {
            Some((c, radius, s, e)) => {
                let span = (e - s).rem_euclid(360.0);
                let span = if span == 0.0 { 360.0 } else { span };
                if span >= 360.0 && v.len() == 1 {
                    // A whole circle from one vertex: two halves.
                    let half = on_circle(c, radius, s + 180.0);
                    ops.push(Op::Arc {
                        mid: nm(on_circle(c, radius, s + 90.0), r),
                        to: nm(half, r),
                    });
                    ops.push(Op::Arc {
                        mid: nm(on_circle(c, radius, s + 270.0), r),
                        to,
                    });
                    continue;
                }
                ops.push(Op::Arc {
                    mid: nm(on_circle(c, radius, s + span / 2.0), r),
                    to,
                });
            }
            None => ops.push(Op::Line { to }),
        }
    }
    if ops.len() < 2 {
        return None;
    }
    Some(Contour { start, edges: ops })
}

/// Board6's outline: `KIND<i>` (0 line, 1 arc), `VX<i>`, `VY<i>`,
/// `CX<i>`, `CY<i>`, `R<i>`, `SA<i>`, `EA<i>`.
pub fn outline_edges(board: &Props) -> Vec<Edge> {
    let mut out = Vec::new();
    let mut i = 0;
    while board.get(&format!("KIND{i}")).is_some() && i < 100_000 {
        let l = |k: &str| raw(board, &format!("{k}{i}")).unwrap_or(0);
        let at = [l("VX"), l("VY")];
        let arc = (board.int(&format!("KIND{i}")) == 1).then(|| {
            (
                [l("CX"), l("CY")],
                l("R"),
                board
                    .get(&format!("SA{i}"))
                    .and_then(pcb::real)
                    .unwrap_or(0.0),
                board
                    .get(&format!("EA{i}"))
                    .and_then(pcb::real)
                    .unwrap_or(0.0),
            )
        });
        out.push(Edge { at, arc });
        i += 1;
    }
    out
}

/// A shape-based region's outline as edges.
pub fn region_edges(s: &pcb::ShapeRegion) -> Vec<Edge> {
    s.outline
        .iter()
        .map(|v| Edge {
            at: [i64::from(v.at[0]), i64::from(v.at[1])],
            arc: v.arc.then_some((
                [i64::from(v.centre[0]), i64::from(v.centre[1])],
                i64::from(v.radius),
                v.start,
                v.end,
            )),
        })
        .collect()
}

/// The board's outline and its cutouts (`Regions6` marked
/// `ISBOARDCUTOUT`, from their exact `ShapeBasedRegions6` twins; the
/// `BoardRegions` storage is the rigid board's outline again).
pub fn outline(
    doc: &PcbDoc,
    source: &str,
    r: &mut Rounding,
) -> Result<
    (
        crate::board::file::Contour,
        Vec<crate::board::file::Contour>,
    ),
    Error,
> {
    let o = contour_of(&outline_edges(&doc.board), r).ok_or_else(|| {
        Error::new(
            Code::BoardOutlineInvalid,
            format!("{source}: the board has no outline (Board6's KIND, VX, VY keys)"),
        )
        .with("path", source)
    })?;
    let regions: Vec<&super::pcblib::Prim> = doc
        .prims
        .iter()
        .filter(|(s, ..)| *s == "Regions6")
        .map(|(.., p)| p)
        .collect();
    let mut cutouts = Vec::new();
    for (i, p) in regions.iter().enumerate() {
        let super::pcblib::Prim::Region {
            params, outline, ..
        } = p
        else {
            continue;
        };
        if !params.yes("ISBOARDCUTOUT") {
            continue;
        }
        let edges = match doc.shape_regions.get(i) {
            Some(s) if regions.len() == doc.shape_regions.len() => region_edges(s),
            _ => outline
                .iter()
                .filter_map(|v| {
                    Some(Edge {
                        at: [
                            v[0].is_finite().then_some(v[0].round_ties_even() as i64)?,
                            v[1].is_finite().then_some(v[1].round_ties_even() as i64)?,
                        ],
                        arc: None,
                    })
                })
                .collect(),
        };
        if let Some(c) = contour_of(&edges, r) {
            cutouts.push(c);
        }
    }
    Ok((o, cutouts))
}

/// Each sheet file's parts: their component, unit and symbol index.
pub type Placed = BTreeMap<String, Vec<(Key, Option<u32>, usize)>>;

/// Each board component's occurrence by its index, and the indices of
/// those no schematic part is.
pub type Joins = (BTreeMap<usize, Vec<Key>>, Vec<usize>);

/// What the schematic gives the board: the KiCad-form sheets the design
/// was built from and each file's parts by their symbol.
pub struct Sch<'a> {
    pub files: &'a crate::kicad::hier::Files,
    pub placed: &'a Placed,
}

impl Sch<'_> {
    /// Each part's component, by its file and any of its units' uid.
    pub fn components(&self) -> BTreeMap<(String, String), Key> {
        let mut out = BTreeMap::new();
        for (file, list) in self.placed {
            let Some(s) = self.files.sheets.get(file) else {
                continue;
            };
            for (ck, _, i) in list {
                if let Some(si) = s.symbols.get(*i) {
                    out.insert((file.clone(), si.uuid.clone()), ck.clone());
                }
            }
        }
        out
    }

    /// A placement's occurrence from its `SOURCEUNIQUEID`
    /// (`\<sheet-symbol uid>…\<part uid>`, observed): the instances from
    /// the root, then the component. A flat project's top sheets hang
    /// under the root's own sheet symbols, which the board doesn't name.
    pub fn occurrence(
        &self,
        index: &BTreeMap<(String, String), Key>,
        source_uid: &str,
        hier_path: &str,
    ) -> Option<Vec<Key>> {
        let segs: Vec<&str> = source_uid.split('\\').filter(|s| !s.is_empty()).collect();
        let (comp, syms) = segs.split_last()?;
        let rooms: Vec<&str> = hier_path.split('\\').collect();
        let walk = |start: &str, mut path: Vec<Key>| -> Option<Vec<Key>> {
            let mut file = start.to_owned();
            for (d, s) in syms.iter().enumerate() {
                let sheet = self.files.sheets.get(&file)?;
                let cands: Vec<&crate::kicad::sch::SheetSym> = sheet
                    .sheets
                    .iter()
                    .filter(|x| x.uuid == *s || x.uuid.starts_with(&format!("{s}:")))
                    .collect();
                let sym = match cands.as_slice() {
                    [one] => *one,
                    [] => return None,
                    many => {
                        // A `Repeat`'s channels: the one the path names.
                        let room = rooms.get(d + 1).copied().unwrap_or("");
                        many.iter()
                            .find(|x| x.name == room)
                            .copied()
                            .unwrap_or(many[0])
                    }
                };
                path.push(Key::new("instance", format!("{file}:{}", sym.uuid)));
                file = sym.file.clone();
            }
            let ck = index.get(&(file, (*comp).to_owned()))?;
            path.push(ck.clone());
            Some(path)
        };
        let root = &self.files.root;
        walk(root, Vec::new()).or_else(|| {
            // A path from below the top (a flat project's sheets, or a
            // board drawn before the design gained a level above): from
            // the one sheet holding its first sheet symbol (or part),
            // where that sheet occurs once.
            let first = syms.first().copied().unwrap_or(comp);
            let holders: Vec<&String> = self
                .files
                .sheets
                .iter()
                .filter(|(_, s)| {
                    s.sheets
                        .iter()
                        .any(|x| x.uuid == first || x.uuid.starts_with(&format!("{first}:")))
                        || s.symbols.iter().any(|x| x.uuid == first)
                })
                .map(|(f, _)| f)
                .collect();
            let [file] = holders.as_slice() else {
                return None;
            };
            let paths = self.paths();
            match paths.get(*file).map(Vec::as_slice) {
                Some([one]) => walk(file, one.clone()),
                _ => None,
            }
        })
    }

    /// Every occurrence of every sheet: its instances from the root.
    fn paths(&self) -> BTreeMap<String, Vec<Vec<Key>>> {
        let mut out: BTreeMap<String, Vec<Vec<Key>>> = BTreeMap::new();
        let mut stack = vec![(self.files.root.clone(), Vec::new())];
        while let Some((file, path)) = stack.pop() {
            if path.len() > 64 {
                continue;
            }
            if let Some(s) = self.files.sheets.get(&file) {
                for sh in &s.sheets {
                    let mut p = path.clone();
                    p.push(Key::new("instance", format!("{file}:{}", sh.uuid)));
                    stack.push((sh.file.clone(), p));
                }
            }
            out.entry(file).or_default().push(path);
        }
        out
    }
}

/// Each component's designator on the board: its designator text's
/// (a `WideStrings6` text when it names one), by component index.
pub fn designators(doc: &PcbDoc) -> BTreeMap<usize, String> {
    let mut out = BTreeMap::new();
    for (_, _, pre, p) in &doc.prims {
        let super::pcblib::Prim::Text {
            text,
            wide,
            designator: true,
            ..
        } = p
        else {
            continue;
        };
        let Some(ci) = pre.component else { continue };
        let t = u32::try_from(*wide)
            .ok()
            .and_then(|w| doc.wide.get(&w))
            .cloned()
            .unwrap_or_else(|| text.clone());
        out.entry(usize::from(ci)).or_insert(t);
    }
    out
}

/// Each board component's occurrence, the designators
/// the board gives laid over the design's (refdes overrides where they
/// differ, counted once), and the components no schematic part is
/// (their indices, for a board-only part of their own).
pub fn placements(
    doc: &PcbDoc,
    sch: &Sch,
    design: &mut crate::import::model::Design,
    source: &str,
    notes: &mut Vec<Note>,
) -> Result<Joins, Error> {
    let index = sch.components();
    let des = designators(doc);
    let mut occ: BTreeMap<usize, Vec<Key>> = BTreeMap::new();
    let mut seen: BTreeMap<Vec<Key>, usize> = BTreeMap::new();
    let mut unlinked = Vec::new();
    let mut renamed = 0usize;
    for (ci, c) in doc.components.iter().enumerate() {
        let uid = c.get("SOURCEUNIQUEID").unwrap_or("");
        let Some(path) = sch.occurrence(&index, uid, c.get("SOURCEHIERARCHICALPATH").unwrap_or(""))
        else {
            unlinked.push(ci);
            continue;
        };
        if let Some(other) = seen.insert(path.clone(), ci) {
            let name = |i: usize| {
                des.get(&i)
                    .cloned()
                    .unwrap_or_else(|| format!("component {i}"))
            };
            return Err(Error::new(
                Code::ImportConnectionAmbiguous,
                format!(
                    "{source}: {} and {} both place one schematic part ({uid})",
                    name(other),
                    name(ci)
                ),
            )
            .with("source", source)
            .with("item", name(ci))
            .with("reason", "placed_twice"));
        }
        // The board's designator over the design's.
        if let Some(d) = des.get(&ci).filter(|d| crate::conn::refdes_ok(d)) {
            let root = design.root.clone();
            let ck = path.last().expect("a component").clone();
            if path.len() == 1 {
                if let Some(comp) = design
                    .blocks
                    .get_mut(&root)
                    .and_then(|b| b.components.get_mut(&ck))
                    && comp.refdes != *d
                {
                    comp.refdes = d.clone();
                    renamed += 1;
                }
            } else {
                let own = design
                    .blocks
                    .values()
                    .find_map(|b| b.components.get(&ck))
                    .map(|c| c.refdes.clone())
                    .unwrap_or_default();
                if let Some(i) = design
                    .blocks
                    .get_mut(&root)
                    .and_then(|b| b.instances.get_mut(&path[0]))
                {
                    let key = path[1..].to_vec();
                    let now = i.overrides.get(&key).cloned().unwrap_or(own.clone());
                    if now != *d {
                        renamed += 1;
                        if *d == own {
                            i.overrides.remove(&key);
                        } else {
                            i.overrides.insert(key, d.clone());
                        }
                    }
                }
            }
        }
        occ.insert(ci, path);
    }
    if renamed > 0 {
        notes.push(
            Note::warning(
                Code::ImportRenamed,
                source,
                "designators",
                "designators the board gives over the schematic's (its annotation, its channels)",
            )
            .with("count", renamed),
        );
    }
    for &ci in &unlinked {
        let c = &doc.components[ci];
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                &des.get(&ci)
                    .cloned()
                    .unwrap_or_else(|| format!("component {ci}")),
                "a board component no schematic part is: a part of the board's own",
            )
            .with("reason", "unlinked_component")
            .with("pattern", c.get("PATTERN").unwrap_or("")),
        );
    }
    Ok((occ, unlinked))
}

/// A board component's placement.
pub fn placement(c: &Props, r: &mut Rounding) -> crate::board::file::Placement {
    use crate::board::file::{Placement, PlacementSide};
    Placement {
        at: [
            units::nm(raw(c, "X").unwrap_or(0), r),
            units::nm(raw(c, "Y").unwrap_or(0), r),
        ],
        rotation_mdeg: units::mdeg(c.get("ROTATION").and_then(pcb::real).unwrap_or(0.0), r),
        side: if c
            .get("LAYER")
            .is_some_and(|l| l.eq_ignore_ascii_case("BOTTOM"))
        {
            PlacementSide::Bottom
        } else {
            PlacementSide::Top
        },
        ..Placement::default()
    }
}

/// The board mapped onto the model, its components joined to the design
/// (a part of the board's own for each the schematic lacks).
pub fn map(
    doc: &PcbDoc,
    source: &str,
    sch: &Sch,
    design: &mut crate::import::model::Design,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) -> Result<crate::import::model::Board, Error> {
    let layers = layers(&doc.board, source, notes, r)?;
    let (outline, cutouts) = outline(doc, source, r)?;
    let (occ, _unlinked) = placements(doc, sch, design, source, notes)?;
    let copper = layers
        .stackup
        .as_ref()
        .map_or(layers.copper.len(), Stackup::copper);
    let mut b = crate::import::model::Board {
        name: source
            .rsplit('/')
            .next()
            .unwrap_or(source)
            .trim_end_matches(".PcbDoc")
            .to_owned(),
        outline,
        cutouts,
        stackup: layers.stackup.clone(),
        preset: crate::board::preset::base_for(copper),
        rules: Default::default(),
        class_rules: BTreeMap::new(),
        placements: BTreeMap::new(),
        tracks: BTreeMap::new(),
        vias: BTreeMap::new(),
        holes: BTreeMap::new(),
        pours: BTreeMap::new(),
        keepouts: BTreeMap::new(),
        drawings: BTreeMap::new(),
    };
    for (ci, path) in &occ {
        b.placements
            .insert(path.clone(), placement(&doc.components[*ci], r));
    }
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> Props {
        Props(
            pairs
                .iter()
                .map(|(k, v)| (k.to_ascii_uppercase(), (*v).to_owned()))
                .collect(),
        )
    }

    #[test]
    fn copper_ids_come_from_the_v9_layer_ids_not_their_place() {
        let mut kv: Vec<(String, String)> = Vec::new();
        let stack = [
            ("Top Solder", None, Some(3)),
            ("Top Layer", Some(0x0100_0001), None),
            ("PP1", None, Some(2)),
            ("L2", Some(0x0100_0004), None),
            ("Core", None, Some(1)),
            ("L3", Some(0x0100_0002), None),
            ("PP2", None, Some(2)),
            ("Bottom Layer", Some(0x0100_FFFF), None),
        ];
        for (k, (name, id, diel)) in stack.iter().enumerate() {
            kv.push((format!("V9_STACK_LAYER{k}_NAME"), (*name).into()));
            if let Some(id) = id {
                kv.push((format!("V9_STACK_LAYER{k}_LAYERID"), id.to_string()));
                kv.push((format!("V9_STACK_LAYER{k}_COPTHICK"), "1.4mil".into()));
            } else {
                kv.push((format!("V9_STACK_LAYER{k}_LAYERID"), "16973825".into()));
                kv.push((
                    format!("V9_STACK_LAYER{k}_DIELTYPE"),
                    diel.unwrap().to_string(),
                ));
                kv.push((format!("V9_STACK_LAYER{k}_DIELHEIGHT"), "10mil".into()));
                kv.push((format!("V9_STACK_LAYER{k}_DIELCONST"), "4.2".into()));
                kv.push((format!("V9_STACK_LAYER{k}_DIELMATERIAL"), "FR-4\r".into()));
            }
        }
        for (a, b) in [("1", "4"), ("4", "2"), ("2", "32")] {
            kv.push((format!("LAYER{a}NEXT"), b.into()));
        }
        let p = props(
            &kv.iter()
                .map(|(a, b)| (a.as_str(), b.as_str()))
                .collect::<Vec<_>>(),
        );
        let l = layers(&p, "b.PcbDoc", &mut Vec::new(), &mut Rounding::default()).unwrap();
        assert_eq!(l.copper[&1], CopperLayer::Top);
        assert_eq!(l.copper[&4], CopperLayer::Inner(1));
        assert_eq!(l.copper[&2], CopperLayer::Inner(2));
        assert_eq!(l.copper[&32], CopperLayer::Bottom);
        let s = l.stackup.unwrap();
        assert_eq!(s.copper(), 4);
        assert_eq!(s.layers.len(), 7, "solder resist left out: {s:?}");
        let StackLayer::Dielectric {
            material,
            er_ppm,
            thickness_nm,
            ..
        } = &s.layers[1]
        else {
            panic!()
        };
        assert_eq!(material.as_deref(), Some("FR-4"));
        assert_eq!(*er_ppm, Some(4_200_000));
        assert_eq!(*thickness_nm, 254_000);
    }

    #[test]
    fn a_legacy_board_follows_its_chain_and_names_its_planes() {
        let p = props(&[
            ("LAYER1NEXT", "40"),
            ("LAYER40NEXT", "39"),
            ("LAYER39NEXT", "32"),
            ("PLANE1NETNAME", "VCC"),
            ("PLANE2NETNAME", "GND"),
            ("PLANE2PULLBACK", "20mil"),
            ("PLANE3NETNAME", "(No Net)"),
            ("LAYER1DIELHEIGHT", "5mil"),
            ("LAYER40DIELHEIGHT", "40mil"),
            ("LAYER39DIELHEIGHT", "5mil"),
        ]);
        let mut notes = Vec::new();
        let l = layers(&p, "b.PcbDoc", &mut notes, &mut Rounding::default()).unwrap();
        assert_eq!(l.copper.len(), 4);
        assert_eq!(l.copper[&40], CopperLayer::Inner(1));
        assert_eq!(l.planes[&40], (Some("GND".into()), 508_000));
        assert_eq!(l.planes[&39].0.as_deref(), Some("VCC"));
        assert!(l.stackup.is_some());
        assert_eq!(notes[0].0.error.details["reason"], "legacy_dielectrics");
    }

    #[test]
    fn an_outline_of_lines_and_arcs_bulges_outward_whichever_way_its_arcs_run() {
        use crate::board::file::Op;
        // A 1000 × 1000 mil square with its lower-left corner rounded
        // (r 100 mil), run clockwise: vertex 1 sits at the arc's EA end.
        let p = props(&[
            ("KIND0", "0"),
            ("VX0", "0mil"),
            ("VY0", "100mil"),
            ("KIND1", "0"),
            ("VX1", "0mil"),
            ("VY1", "1000mil"),
            ("KIND2", "0"),
            ("VX2", "1000mil"),
            ("VY2", "1000mil"),
            ("KIND3", "0"),
            ("VX3", "1000mil"),
            ("VY3", "0mil"),
            ("KIND4", "1"),
            ("VX4", "100mil"),
            ("VY4", "0mil"),
            ("CX4", "100mil"),
            ("CY4", "100mil"),
            ("R4", "100mil"),
            ("SA4", " 1.80000000000000E+0002"),
            ("EA4", " 2.70000000000000E+0002"),
            ("KIND5", "0"),
            ("VX5", "0mil"),
            ("VY5", "100mil"),
        ]);
        let c = contour_of(&outline_edges(&p), &mut Rounding::default()).unwrap();
        assert_eq!(c.edges.len(), 5);
        let Op::Arc { mid, to } = &c.edges[4] else {
            panic!("{c:?}")
        };
        assert_eq!(*to, [0, 2_540_000]);
        // The middle of 180°–270° about (100, 100) mil: toward the corner.
        let m = 2_540_000 - (2_540_000f64 / 2f64.sqrt()).round() as i64;
        assert!(
            (mid[0] - m).abs() <= 1 && (mid[1] - m).abs() <= 1,
            "{mid:?}"
        );
    }

    #[test]
    fn a_chain_that_loops_or_disagrees_is_refused() {
        let p = props(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "1")]);
        let e = layers(&p, "b", &mut Vec::new(), &mut Rounding::default()).unwrap_err();
        assert_eq!(e.details["reason"], "stack");
    }
}
