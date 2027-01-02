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
use std::collections::{BTreeMap, BTreeSet};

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
        form: None,
        material: subs.iter().find_map(|s| s.1.clone()),
        er_ppm: weighted(|s| s.2),
        loss_ppm: weighted(|s| s.3),
        er_at_hz: None,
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
            layers.push(StackLayer::copper(thick(
                board,
                &format!("LAYER{id}COPTHICK"),
                35_000,
                r,
            )));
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
                layers.push(StackLayer::copper(thick(
                    board,
                    &key("COPTHICK"),
                    35_000,
                    r,
                )));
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
    let s = Stackup {
        layers,
        ..Default::default()
    };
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
    let mut here = start;
    for i in 0..v.len() {
        let to = nm(v[(i + 1) % v.len()].at, r);
        // A vertex repeated (an edge of no length) is one vertex.
        if to == here && v[i].arc.is_none_or(|_| v.len() > 1) {
            continue;
        }
        here = to;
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

/// Whether ryueda's boards take `c` as a closed outline: its edges of
/// length, not crossing or touching itself (`board::outline`'s judge).
pub fn contour_ok(c: &crate::board::file::Contour) -> bool {
    match crate::board::outline::contour(c) {
        Ok(k) => {
            let r = crate::board::outline::ring(&k);
            r.len() >= 3 && crate::board::outline::simple(&r)
        }
        Err(_) => false,
    }
}

/// Whether every point of `inner`'s ring lies inside `outer`'s (even-odd).
fn ring_inside(outer: &crate::board::file::Contour, inner: &crate::board::file::Contour) -> bool {
    let (Ok(o), Ok(i)) = (
        crate::board::outline::contour(outer),
        crate::board::outline::contour(inner),
    ) else {
        return false;
    };
    let (o, i) = (
        crate::board::outline::ring(&o),
        crate::board::outline::ring(&i),
    );
    let inside = |p: ryu_board::geom::Point| {
        let mut c = false;
        for k in 0..o.len() {
            let (a, b) = (o[k], o[(k + 1) % o.len()]);
            if (a.y > p.y) != (b.y > p.y) {
                let x = i128::from(a.x)
                    + i128::from(b.x - a.x) * i128::from(p.y - a.y) / i128::from(b.y - a.y);
                if i128::from(p.x) < x {
                    c = !c;
                }
            }
        }
        c
    };
    i.iter().all(|p| inside(*p))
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
            let ck = index
                .get(&(file.clone(), (*comp).to_owned()))
                .or_else(|| self.elsewhere(index, &file, comp))?;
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

    /// The part a board names by the ID of a unit another sheet than
    /// `file`, where its path leads, draws (ryueda 25.C, #1396: titan's U1,
    /// its unit 10's ID under the main sheet's symbol): the one part with a
    /// unit of that ID that has a unit on `file` too. None where no part or
    /// several have, so a stray ID on another sheet names nothing.
    fn elsewhere<'k>(
        &self,
        index: &'k BTreeMap<(String, String), Key>,
        file: &str,
        uid: &str,
    ) -> Option<&'k Key> {
        let here = self.placed.get(file)?;
        let found: BTreeSet<&Key> = self
            .placed
            .keys()
            .filter_map(|f| index.get(&(f.clone(), uid.to_owned())))
            .filter(|ck| here.iter().any(|(k, ..)| k == *ck))
            .collect();
        match found.len() {
            1 => found.into_iter().next(),
            _ => None,
        }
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

/// An occurrence that names a split part through one of its units' sheets
/// taken to the part's home: the block holding the component, by its one
/// occurrence (11.A keeps a split part in its lowest unit's sheet).
fn home(design: &crate::import::model::Design, path: Vec<Key>) -> Option<Vec<Key>> {
    let ck = path.last()?.clone();
    let mut block = design.root.clone();
    for ik in &path[..path.len() - 1] {
        block = design.blocks.get(&block)?.instances.get(ik)?.of.clone();
    }
    if design.blocks.get(&block)?.components.contains_key(&ck) {
        return Some(path);
    }
    let target = design
        .blocks
        .iter()
        .find(|(_, b)| b.components.contains_key(&ck))
        .map(|(k, _)| k.clone())?;
    let mut found: Vec<Vec<Key>> = Vec::new();
    let mut stack: Vec<(Key, Vec<Key>)> = vec![(design.root.clone(), Vec::new())];
    while let Some((b, p)) = stack.pop() {
        if p.len() > 64 {
            continue;
        }
        if b == target {
            found.push(p.clone());
        }
        if let Some(bl) = design.blocks.get(&b) {
            for (ik, i) in &bl.instances {
                let mut q = p.clone();
                q.push(ik.clone());
                stack.push((i.of.clone(), q));
            }
        }
    }
    match found.as_slice() {
        [one] => {
            let mut p = one.clone();
            p.push(ck);
            Some(p)
        }
        _ => None,
    }
}

/// Each component's designator on the board: its designator text's
/// (a `WideStrings6` text when it names one), by component index.
/// A board string's rotation as ryueda stores it (#1814, ryueda 26.B).
/// ryueda draws a mirrored drawing turned, then mirrored (`M·R(θ)`:
/// `board::drawing` negates the turn under a mirroring place); Altium's
/// mirrored string is mirrored, then turned (`R(θ)·M`, its box hanging
/// from its lower right, as `text::from_corner` takes it). The two agree
/// at 0° and 180° and differ by a half turn at 90° and 270°, so a
/// mirrored string's turn is stored negated: `M·R(−θ) = R(θ)·M`.
pub(crate) fn drawn_rotation(rot: i64, mirrored: bool) -> i64 {
    if mirrored {
        (-rot).rem_euclid(360_000)
    } else {
        rot
    }
}

pub fn designators(doc: &PcbDoc) -> BTreeMap<usize, String> {
    placed_texts(doc, true)
}

/// Each component's comment as the board shows it (#1815).
fn comments(doc: &PcbDoc) -> BTreeMap<usize, String> {
    placed_texts(doc, false)
}

/// Each component's designator (`designator`) or comment string, the
/// first its primitives hold.
fn placed_texts(doc: &PcbDoc, designator: bool) -> BTreeMap<usize, String> {
    let mut out = BTreeMap::new();
    for (_, _, pre, p) in &doc.prims {
        let super::pcblib::Prim::Text {
            text,
            wide,
            designator: d,
            comment: c,
            ..
        } = p
        else {
            continue;
        };
        if !(if designator { *d } else { *c }) {
            continue;
        }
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
        let Some(path) = sch
            .occurrence(&index, uid, c.get("SOURCEHIERARCHICALPATH").unwrap_or(""))
            .and_then(|p| home(design, p))
        else {
            unlinked.push(ci);
            continue;
        };
        if let Some(other) = seen.get(&path) {
            // Two board parts of one schematic part (titan's R20 and R29):
            // the second a part of the board's own, said.
            let name = |i: usize| {
                des.get(&i)
                    .cloned()
                    .unwrap_or_else(|| format!("component {i}"))
            };
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    source,
                    &name(ci),
                    &format!(
                        "places the schematic part {} places too: a part of the board's own",
                        name(*other)
                    ),
                )
                .with("reason", "placed_twice"),
            );
            unlinked.push(ci);
            continue;
        }
        seen.insert(path.clone(), ci);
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
    Ok((occ, unlinked))
}

/// A board component's placement. Altium mirrors a bottom part's footprint
/// about its x axis (y negated) before turning it, as KiCad does; ryueda's
/// placement mirrors about the y axis (`ryu_board::geom::Place`), so a
/// bottom part turns Altium's angle plus 180° (KiCad's import does the same:
/// `kicad::embedded::library_form`).
pub fn placement(c: &Props, r: &mut Rounding) -> crate::board::file::Placement {
    use crate::board::file::{Placement, PlacementSide};
    let bottom = c
        .get("LAYER")
        .is_some_and(|l| l.eq_ignore_ascii_case("BOTTOM"));
    let turn = units::mdeg(c.get("ROTATION").and_then(pcb::real).unwrap_or(0.0), r);
    Placement {
        at: [
            units::nm(raw(c, "X").unwrap_or(0), r),
            units::nm(raw(c, "Y").unwrap_or(0), r),
        ],
        rotation_mdeg: if bottom {
            (turn + 180_000).rem_euclid(360_000)
        } else {
            turn
        },
        side: if bottom {
            PlacementSide::Bottom
        } else {
            PlacementSide::Top
        },
        ..Placement::default()
    }
}

/// A placed component's frame: its origin (raw), turn (degrees) and side.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub at: [i64; 2],
    pub rot: f64,
    pub bottom: bool,
}

impl Frame {
    pub fn of(c: &Props) -> Frame {
        Frame {
            at: [raw(c, "X").unwrap_or(0), raw(c, "Y").unwrap_or(0)],
            // Reduced to [0, 360): any finite turn the file holds, and
            // none for one that isn't (counting quarter turns never
            // overflows).
            rot: c
                .get("ROTATION")
                .and_then(pcb::real)
                .filter(|r| r.is_finite())
                .map_or(0.0, |r| r.rem_euclid(360.0)),
            bottom: c
                .get("LAYER")
                .is_some_and(|l| l.eq_ignore_ascii_case("BOTTOM")),
        }
    }

    /// A board point in the footprint's frame: `diag(1, −1)·R(−rot)·(p − at)`
    /// on the bottom (observed: 11 of 12 asymmetric footprints agree
    /// with their unflipped twins), `R(−rot)·(p − at)` on top. Quarter
    /// turns are exact; others through `ryu_math`.
    pub fn local(&self, p: [f64; 2]) -> [f64; 2] {
        let d = [p[0] - self.at[0] as f64, p[1] - self.at[1] as f64];
        let q = (self.rot / 90.0).round_ties_even();
        let r = if (self.rot - q * 90.0).abs() < 1e-9 {
            let mut v = d;
            for _ in 0..((-(q as i64)).rem_euclid(4)) {
                v = [-v[1], v[0]];
            }
            v
        } else {
            let t = (-self.rot).to_radians();
            let (s, c) = (ryu_math::sin(t), ryu_math::cos(t));
            [d[0] * c - d[1] * s, d[0] * s + d[1] * c]
        };
        if self.bottom { [r[0], -r[1]] } else { r }
    }

    fn local_i(&self, p: [i32; 2]) -> [i32; 2] {
        let l = self.local([f64::from(p[0]), f64::from(p[1])]);
        [l[0].round_ties_even() as i32, l[1].round_ties_even() as i32]
    }

    /// A board angle (degrees) in the footprint's frame.
    pub fn angle(&self, a: f64) -> f64 {
        let l = if self.bottom {
            self.rot - a
        } else {
            a - self.rot
        };
        l.rem_euclid(360.0)
    }

    /// A counterclockwise arc span [s, e] in the footprint's frame (a
    /// mirror swaps its ends).
    fn span(&self, s: f64, e: f64) -> (f64, f64) {
        if self.bottom {
            (self.angle(e), self.angle(s))
        } else {
            (self.angle(s), self.angle(e))
        }
    }

    /// A layer in the footprint's frame: the bottom's sides swapped.
    fn layer(&self, l: u8) -> u8 {
        if !self.bottom {
            return l;
        }
        match l {
            1 => 32,
            32 => 1,
            33 => 34,
            34 => 33,
            35 => 36,
            36 => 35,
            37 => 38,
            38 => 37,
            other => other,
        }
    }
}

/// The board's mechanical layer pairs (`MECHPAIR<n>L1`, `L2` naming
/// `MECHANICAL<k>`, u8 56 + k): a bottom part's drawing on one is its
/// footprint's on the other (observed on LimeSDR's board).
pub fn mech_pairs(board: &Props) -> BTreeMap<u8, u8> {
    let mut out = BTreeMap::new();
    let id = |v: &str| -> Option<u8> {
        let k: u8 = v
            .trim()
            .to_ascii_uppercase()
            .strip_prefix("MECHANICAL")?
            .parse()
            .ok()?;
        (1..=16).contains(&k).then_some(56 + k)
    };
    for n in 0..64 {
        let (Some(a), Some(b)) = (
            board.get(&format!("MECHPAIR{n}L1")).and_then(id),
            board.get(&format!("MECHPAIR{n}L2")).and_then(id),
        ) else {
            continue;
        };
        out.insert(a, b);
        out.insert(b, a);
    }
    out
}

/// A primitive's place in one order, coordinates to 0.1 mil: a board's
/// few raw units of noise don't reorder a footprint.
fn order_key(p: &super::pcblib::Prim) -> String {
    use super::pcblib::Prim;
    let q = |v: i32| (i64::from(v) + 500).div_euclid(1000);
    let pt = |p: [i32; 2]| format!("{},{}", q(p[0]), q(p[1]));
    match p {
        Prim::Arc {
            layer,
            c,
            radius,
            start,
            ..
        } => {
            format!(
                "1 {layer} {} {} {}",
                pt(*c),
                q(*radius),
                start.round() as i64
            )
        }
        Prim::Pad(pd) => format!("2 {} {} {}", pd.name, pd.layer, pt(pd.at)),
        Prim::Via { c, .. } => format!("3 {}", pt(*c)),
        Prim::Track { layer, a, b, .. } => format!("4 {layer} {} {}", pt(*a), pt(*b)),
        Prim::Text {
            layer, at, text, ..
        } => format!("5 {layer} {text} {}", pt(*at)),
        Prim::Fill { layer, a, b, .. } => format!("6 {layer} {} {}", pt(*a), pt(*b)),
        Prim::Region { layer, outline, .. } => format!(
            "7 {layer} {}",
            outline
                .first()
                .map(|v| pt([v[0].round() as i32, v[1].round() as i32]))
                .unwrap_or_default()
        ),
        Prim::Body { layer, params } => {
            format!("8 {layer} {}", params.get("MODELID").unwrap_or(""))
        }
    }
}

/// A placed primitive taken back to its footprint's frame.
pub fn local_prim(
    p: &super::pcblib::Prim,
    f: &Frame,
    wide: &BTreeMap<u32, String>,
    pairs: &BTreeMap<u8, u8>,
) -> super::pcblib::Prim {
    use super::pcblib::Prim;
    let mut p = p.clone();
    let swap = |l: u8| {
        let l = f.layer(l);
        if f.bottom {
            pairs.get(&l).copied().unwrap_or(l)
        } else {
            l
        }
    };
    match &mut p {
        Prim::Arc {
            layer,
            c,
            start,
            end,
            ..
        } => {
            *layer = swap(*layer);
            *c = f.local_i(*c);
            (*start, *end) = f.span(*start, *end);
        }
        Prim::Pad(pd) => {
            pd.layer = swap(pd.layer);
            pd.at = f.local_i(pd.at);
            pd.rotation = f.angle(pd.rotation);
            if f.bottom
                && let Some(sr) = &mut pd.sr6
            {
                sr.offset[1] = -sr.offset[1];
            }
        }
        Prim::Via { c, .. } => *c = f.local_i(*c),
        Prim::Track { layer, a, b, .. } => {
            *layer = swap(*layer);
            *a = f.local_i(*a);
            *b = f.local_i(*b);
        }
        Prim::Text {
            layer,
            at,
            rotation,
            text,
            wide: w,
            comment,
            designator,
            flipped,
            ..
        } => {
            *layer = swap(*layer);
            *at = f.local_i(*at);
            *rotation = f.angle(*rotation);
            // The frame is the board's mirror image on the bottom, so the
            // box's lower corner comes in as its upper one; `mirrored`
            // keeps the board's sense of which end it is (#1685).
            *flipped = f.bottom;
            if let Some(t) = u32::try_from(*w).ok().and_then(|i| wide.get(&i)) {
                *text = t.clone();
            }
            *w = -1;
            // The board's resolved texts are the footprint's fields.
            if *designator {
                *text = ".Designator".into();
            } else if *comment {
                *text = ".Comment".into();
            }
        }
        Prim::Fill {
            layer,
            a,
            b,
            rotation,
        } => {
            *layer = swap(*layer);
            let c = [
                (f64::from(a[0]) + f64::from(b[0])) / 2.0,
                (f64::from(a[1]) + f64::from(b[1])) / 2.0,
            ];
            let h = [
                (f64::from(b[0]) - f64::from(a[0])) / 2.0,
                (f64::from(b[1]) - f64::from(a[1])) / 2.0,
            ];
            let lc = f.local(c);
            *rotation = f.angle(*rotation);
            *a = [
                (lc[0] - h[0]).round_ties_even() as i32,
                (lc[1] - h[1]).round_ties_even() as i32,
            ];
            *b = [
                (lc[0] + h[0]).round_ties_even() as i32,
                (lc[1] + h[1]).round_ties_even() as i32,
            ];
        }
        Prim::Region { layer, outline, .. } => {
            *layer = swap(*layer);
            for v in outline.iter_mut() {
                *v = f.local(*v);
            }
        }
        Prim::Body { params, .. } => {
            let pt = |k: &str| params.get(k).and_then(pcb::length).unwrap_or(0) as f64;
            let l = f.local([pt("MODEL.2D.X"), pt("MODEL.2D.Y")]);
            for (k, v) in [("MODEL.2D.X", l[0]), ("MODEL.2D.Y", l[1])] {
                params
                    .0
                    .insert(k.into(), format!("{}", v.round_ties_even() as i64));
            }
            let rz = params
                .get("MODEL.3D.ROTZ")
                .and_then(pcb::real)
                .unwrap_or(0.0);
            let lz = if f.bottom { rz + f.rot } else { rz - f.rot };
            params
                .0
                .insert("MODEL.3D.ROTZ".into(), format!("{}", lz.rem_euclid(360.0)));
        }
    }
    p
}

/// A board's footprints in library form with their bodies, by key; each
/// component's footprint key and its own field places, by index.
pub type Footprints = (
    BTreeMap<String, (crate::footprint::Footprint, Vec<super::pcblib::BodyRef>)>,
    BTreeMap<usize, (String, crate::board::file::PartFields)>,
);

/// A footprint mended where Altium holds what ryueda's footprints don't
/// (observed on the pinned boards): a pad of no size with a drill is a
/// hole (`npth`, the drill's size), one with none goes; a pad smaller than
/// its drill grows to hold it; a keepout or drawing ryueda refuses goes.
/// How many things were mended.
pub fn mend(fp: &mut crate::footprint::Footprint) -> usize {
    use crate::footprint::{Drill, PadKind};
    let mut n = 0;
    for _ in 0..3 {
        let faults: Vec<(String, String)> = fp
            .check()
            .into_iter()
            .filter(|f| f.is_error())
            .filter_map(|f| {
                Some((
                    f.error.details["pointer"].as_str()?.to_owned(),
                    f.error.message.clone(),
                ))
            })
            .collect();
        if faults.is_empty() {
            break;
        }
        for (ptr, msg) in faults {
            let mut parts = ptr.trim_start_matches('/').splitn(3, '/');
            let (Some(kind), Some(id)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Ok(id) = crate::id::Id::parse(id, "footprint object") else {
                continue;
            };
            match kind {
                "pads" => {
                    let Some(p) = fp.pads.get_mut(&id) else {
                        continue;
                    };
                    let drill = p.drill.as_ref().map(|d| match d {
                        Drill::Round {
                            diameter_nm,
                            offset,
                        } => ([*diameter_nm, *diameter_nm], *offset),
                        Drill::Slot { size, offset } => (*size, *offset),
                    });
                    if msg.contains("size isn't positive") && !msg.contains("drill") {
                        match drill {
                            Some((d, _)) if d[0] > 0 && d[1] > 0 => {
                                p.kind = PadKind::Npth;
                                p.size = d;
                                p.layers = vec!["copper.all".into()];
                                p.number = None;
                            }
                            _ => {
                                fp.pads.remove(&id);
                            }
                        }
                        n += 1;
                    } else if msg.contains("drill reaches outside")
                        && let Some((d, off)) = drill
                    {
                        p.size = [
                            p.size[0].max(2 * off[0].abs() + d[0]),
                            p.size[1].max(2 * off[1].abs() + d[1]),
                        ];
                        n += 1;
                    }
                }
                "keepouts" if fp.keepouts.remove(&id).is_some() => n += 1,
                "graphics" if fp.graphics.remove(&id).is_some() => n += 1,
                _ => {}
            }
        }
    }
    n
}

/// Two footprints alike to within 100 nm (and 100 millidegrees): a part
/// turned other than by quarter turns comes back from the board up to
/// about 50 nm off its twins (odrive's board, observed), while two
/// revisions of a footprint differ by 0.5 µm and more.
fn close(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_i64(), y.as_i64()) {
            (Some(x), Some(y)) => (x - y).abs() <= 100,
            _ => x == y,
        },
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| close(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| close(v, w)))
        }
        _ => a == b,
    }
}

/// A footprint field's place, for a placement.
fn field_place(
    f: &Option<crate::footprint::Field>,
    hidden: bool,
) -> Option<crate::board::file::FieldPlace> {
    f.as_ref().map(|f| crate::board::file::FieldPlace {
        at: Some(f.at),
        rotation_mdeg: Some(f.rotation_mdeg),
        hidden: Some(f.hidden || hidden),
        size_nm: Some(f.size_nm),
        mirrored: f.mirrored,
    })
}

/// The board's footprints in library form, by `<board> <pattern>` (a
/// pattern placed in different forms `<board> <pattern>~2`, …, noted),
/// each component's footprint key by its index, and each footprint's
/// bodies.
pub fn footprints(
    doc: &PcbDoc,
    board: &str,
    mech: &super::pcblib::Mechanical,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) -> Result<Footprints, Error> {
    let pairs = mech_pairs(&doc.board);
    let mut mends: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_comp: BTreeMap<usize, Vec<super::pcblib::Prim>> = BTreeMap::new();
    let mut off_copper: BTreeMap<String, usize> = BTreeMap::new();
    for (storage, _, pre, p) in &doc.prims {
        let Some(ci) = pre.component else { continue };
        if *storage == "Regions6" && pre.polygon.is_some() {
            continue;
        }
        let ci = usize::from(ci);
        // A pad on a mechanical layer is a drawing's, not copper: left
        // out, counted.
        if let super::pcblib::Prim::Pad(pd) = p
            && !matches!(pd.layer, 1 | 32 | 74)
        {
            let pattern = doc.components[ci].get("PATTERN").unwrap_or("").to_owned();
            *off_copper.entry(pattern).or_default() += 1;
            continue;
        }
        let f = Frame::of(&doc.components[ci]);
        by_comp
            .entry(ci)
            .or_default()
            .push(local_prim(p, &f, &doc.wide, &pairs));
    }
    let mut out: BTreeMap<String, (crate::footprint::Footprint, Vec<super::pcblib::BodyRef>)> =
        BTreeMap::new();
    let mut keys = BTreeMap::new();
    let mut noted = super::pcblib::Noted::default();
    let (placed_des, placed_com) = (designators(doc), comments(doc));
    for (ci, c) in doc.components.iter().enumerate() {
        let pattern = c.get("PATTERN").unwrap_or("").trim().to_owned();
        let mut params = Props::default();
        if let Some(h) = c.get("HEIGHT") {
            params.0.insert("HEIGHT".into(), h.to_owned());
        }
        if let Some(d) = c
            .get("FOOTPRINTDESCRIPTION")
            .or_else(|| c.get("DESCRIPTION"))
        {
            params.0.insert("DESCRIPTION".into(), d.to_owned());
        }
        // Each placement stores its primitives in its own order and a
        // line's ends either way: one order, ends sorted, so one
        // footprint is one.
        let mut prims = by_comp.remove(&ci).unwrap_or_default();
        for p in &mut prims {
            let q = |v: [i32; 2]| {
                [
                    (i64::from(v[0]) + 500).div_euclid(1000),
                    (i64::from(v[1]) + 500).div_euclid(1000),
                ]
            };
            if let super::pcblib::Prim::Track { a, b, .. } = p
                && q(*b) < q(*a)
            {
                std::mem::swap(a, b);
            }
        }
        prims.sort_by_cached_key(order_key);
        let raw = super::pcblib::Raw {
            name: pattern.clone(),
            params,
            wide: Vec::new(),
            prims,
        };
        let (mut fp, bodies) = super::pcblib::to_footprint(&raw, mech, r, &mut noted)
            .map_err(|e| e.with("source", board).with("item", &pattern))?;
        let mended = mend(&mut fp);
        if mended > 0 {
            *mends.entry(pattern.clone()).or_default() = mended;
        }
        // The designator's and comment's places are the placement's: one
        // footprint however a designer moved them, each box measured on
        // the string this part shows, so its corner is Altium's (#1815).
        let shown = super::pcblib::placed_fields(
            &raw,
            mech,
            placed_des.get(&ci).map_or("", String::as_str),
            placed_com.get(&ci).map_or("", String::as_str),
        );
        let fields = crate::board::file::PartFields {
            reference: field_place(
                &shown.reference.or_else(|| fp.fields.reference.clone()),
                !c.yes("NAMEON"),
            ),
            value: field_place(
                &shown.value.or_else(|| fp.fields.value.clone()),
                !c.yes("COMMENTON"),
            ),
        };
        let own = std::mem::take(&mut fp.fields);
        let base = format!("{board} {pattern}");
        let mut k = base.clone();
        let mut n = 1;
        loop {
            match out.get(&k) {
                None => {
                    if n > 1 {
                        notes.push(
                            Note::warning(
                                Code::ImportSymbolDiffers,
                                board,
                                &pattern,
                                &format!("placed in another form than its first: imported as {k}"),
                            )
                            .with("kind", "footprint"),
                        );
                    }
                    let mut fp = fp;
                    fp.fields = own.clone();
                    out.insert(k.clone(), (fp, bodies));
                    break;
                }
                Some((held, _))
                    if close(
                        &serde_json::to_value(crate::footprint::Footprint {
                            fields: Default::default(),
                            ..held.clone()
                        })
                        .unwrap_or_default(),
                        &serde_json::to_value(&fp).unwrap_or_default(),
                    ) =>
                {
                    break;
                }
                Some(_) => {
                    n += 1;
                    k = format!("{base}~{n}");
                }
            }
        }
        keys.insert(ci, (k, fields));
    }
    notes.extend(noted.faults(board).into_iter().map(Note));
    for (pattern, n) in mends {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                board,
                &pattern,
                "pads or drawings ryueda's footprints can't hold, made ones they can (a pad of no size a hole, a pad smaller than its drill grown to it) or left out",
            )
            .with("reason", "footprint_fault")
            .with("count", n),
        );
    }
    for (pattern, n) in off_copper {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                board,
                &pattern,
                "pads on a mechanical layer: a drawing's, not copper",
            )
            .with("reason", "pad_layer")
            .with("count", n),
        );
    }
    Ok((out, keys))
}

/// Counts of copper left out, by reason, for one note each.
#[derive(Default)]
pub(crate) struct Left(BTreeMap<&'static str, usize>);

impl Left {
    pub(crate) fn add(&mut self, reason: &'static str) {
        *self.0.entry(reason).or_default() += 1;
    }

    pub(crate) fn notes(self, source: &str, what: &str, notes: &mut Vec<Note>) {
        for (reason, n) in self.0 {
            let why = match reason {
                "no_net" => "on no net",
                "no_pad" => "on a net no placed pad or rail is on",
                "duplicate" => "the same as another",
                "layer" => "on a copper layer the board's stack lacks",
                "plane" => "on an internal plane, which copper drawn there splits",
                "multi_layer" => "on every copper layer at once",
                "undrawable" => "ryueda can't draw",
                "mask_polygon" => "on a layer that isn't copper (a mask's)",
                "polygon_type" => "of a polygon type ryueda doesn't pour",
                "degenerate" if what == "tracks" => "of no length",
                "degenerate" => "with fewer than three points",
                "free_copper" => "of copper drawn on no net",
                "contour" => "whose outline crosses or touches itself",
                "cutout" => "board cutouts crossing themselves or the outline",
                "open_keepout" => "keep-out lines that don't close",
                "region_kind" => "regions of a kind ryueda doesn't read",
                "via_without_drill" => "with no drill hole at them",
                _ => reason,
            };
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    source,
                    what,
                    &format!("{n} {what} {why}: left out"),
                )
                .with("reason", reason)
                .with("count", n),
            );
        }
    }
}

/// Each net's reference: a placed pad on it (its occurrence and number,
/// the first by occurrence), else the rail of its name.
fn net_refs(
    doc: &PcbDoc,
    occ: &BTreeMap<usize, Vec<Key>>,
    rails: &std::collections::BTreeSet<String>,
) -> BTreeMap<u16, crate::import::model::NetRef> {
    use crate::import::model::NetRef;
    let mut out: BTreeMap<u16, NetRef> = BTreeMap::new();
    for (_, _, pre, p) in &doc.prims {
        let (super::pcblib::Prim::Pad(pd), Some(n), Some(ci)) = (p, pre.net, pre.component) else {
            continue;
        };
        let Some(path) = occ.get(&usize::from(ci)) else {
            continue;
        };
        let cand = NetRef::Pad(path.clone(), pd.name.clone());
        match out.get(&n) {
            Some(held) if *held <= cand => {}
            _ => {
                out.insert(n, cand);
            }
        }
    }
    for (i, net) in doc.nets.iter().enumerate() {
        let Ok(n) = u16::try_from(i) else { break };
        let name = net.get("NAME").unwrap_or("").to_uppercase();
        if !out.contains_key(&n) && rails.contains(&name) {
            out.insert(n, NetRef::Rail(name));
        }
    }
    out
}

/// A via's stack read into ryueda's (ryueda 22.B, #1402): its diameter
/// on each copper layer `layer` names that differs from `own` (stack
/// mode 1 or 2 only), and its unused rule from Altium's per-layer
/// removal flags. Altium's flags are per layer, ryueda's rule the via's:
/// a via whose outer layers are never removed keeps its ends.
pub fn via_stack(
    stack: &super::pcblib::ViaStack,
    own: i64,
    layer: &dyn Fn(u8) -> Option<CopperLayer>,
    r: &mut Rounding,
) -> (BTreeMap<CopperLayer, i64>, crate::footprint::Unused) {
    use crate::footprint::Unused;
    let mut by = BTreeMap::new();
    if stack.mode != 0 {
        for (k, d) in stack.diameters.iter().enumerate() {
            let Some(l) = layer((k + 1) as u8) else {
                continue;
            };
            let d = units::nm(i64::from(*d), r);
            if d > 0 && d != own {
                by.insert(l, d);
            }
        }
    }
    let unused = if !stack.removed.iter().any(|x| *x) {
        Unused::Keep
    } else if !stack.removed[0] && !stack.removed[31] {
        Unused::RemoveKeepEnds
    } else {
        Unused::Remove
    };
    (by, unused)
}

/// The board's free tracks, arcs and vias, each on its net by a pad it
/// reaches or a rail, keyed by its contents (Altium's tracks have no
/// identity: an untouched one keeps its key through an update). Copper
/// owned by a component is its footprint's; a pour's tracks and a
/// plane's edges (polygon `0xFFFE`) are the pours'.
fn free_copper(
    doc: &PcbDoc,
    layers: &Layers,
    refs: &BTreeMap<u16, crate::import::model::NetRef>,
    b: &mut crate::import::model::Board,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) {
    use super::pcblib::Prim;
    use crate::board::file::{Contour, Op, Track, Via};
    let (mut tracks, mut vias) = (Left::default(), Left::default());
    // What netless vias lose as holes, counted: one note each.
    let mut lost: BTreeMap<crate::import::model::Lost, usize> = BTreeMap::new();
    let net_name = |n: u16| {
        doc.nets
            .get(usize::from(n))
            .and_then(|p| p.get("NAME"))
            .unwrap_or("")
    };
    let nm = |v: i32, r: &mut Rounding| units::nm(i64::from(v), r);
    for (_, _, pre, p) in &doc.prims {
        if pre.component.is_some() || pre.polygon.is_some() {
            continue;
        }
        match p {
            Prim::Track {
                layer,
                a,
                b: e,
                width,
            } => {
                if *layer == 56 || pre.flags & 0x200 != 0 {
                    continue;
                }
                // One of no net is a copper drawing (`shapes`, #2175).
                let Some(n) = pre.net else {
                    continue;
                };
                let Some(l) = layers.copper.get(layer) else {
                    if is_copper(*layer) {
                        tracks.add("layer");
                    }
                    continue;
                };
                let Some(nr) = refs.get(&n) else {
                    tracks.add("no_pad");
                    continue;
                };
                let (pa, pb) = ([nm(a[0], r), nm(a[1], r)], [nm(e[0], r), nm(e[1], r)]);
                if pa == pb {
                    tracks.add("degenerate");
                    continue;
                }
                let key = Key::new(
                    "track",
                    format!(
                        "{layer}:{}:{},{}:{},{}:{width}",
                        net_name(n),
                        a[0],
                        a[1],
                        e[0],
                        e[1]
                    ),
                );
                if let Some(piece) = super::gap::Piece::track(*a, *e, *width) {
                    b.in_file.items.insert(key.clone(), piece);
                }
                let t = Track::straight(String::new(), *l, nm(*width, r), vec![pa, pb]);
                if b.tracks.insert(key, (nr.clone(), t)).is_some() {
                    tracks.add("duplicate");
                }
            }
            Prim::Arc {
                layer,
                c,
                radius,
                start,
                end,
                width,
            } => {
                if *layer == 56 || pre.flags & 0x200 != 0 {
                    continue;
                }
                // One of no net is a copper drawing (`shapes`, #2175).
                let Some(n) = pre.net else {
                    continue;
                };
                let Some(l) = layers.copper.get(layer) else {
                    if is_copper(*layer) {
                        tracks.add("layer");
                    }
                    continue;
                };
                let Some(nr) = refs.get(&n) else {
                    tracks.add("no_pad");
                    continue;
                };
                let cc = [i64::from(c[0]), i64::from(c[1])];
                let rad = i64::from(*radius);
                let span = (end - start).rem_euclid(360.0);
                let span = if span == 0.0 { 360.0 } else { span };
                let at = |deg: f64, r: &mut Rounding| {
                    let p = on_circle(cc, rad, deg);
                    [units::nm(p[0], r), units::nm(p[1], r)]
                };
                let s0 = at(*start, r);
                let edges = if span >= 360.0 {
                    vec![
                        Op::Arc {
                            mid: at(start + 90.0, r),
                            to: at(start + 180.0, r),
                        },
                        Op::Arc {
                            mid: at(start + 270.0, r),
                            to: s0,
                        },
                    ]
                } else {
                    vec![Op::Arc {
                        mid: at(start + span / 2.0, r),
                        to: at(start + span, r),
                    }]
                };
                let key = Key::new(
                    "track",
                    format!(
                        "{layer}:{}:arc:{},{}:{radius}:{start}:{end}:{width}",
                        net_name(n),
                        c[0],
                        c[1]
                    ),
                );
                // An arc too short to bend at nm (its three points in a
                // line) is a straight track; one of no length goes.
                let flat = edges.len() == 1
                    && match edges[0] {
                        Op::Arc { mid, to } => {
                            (i128::from(mid[0] - s0[0]) * i128::from(to[1] - s0[1])
                                - i128::from(mid[1] - s0[1]) * i128::from(to[0] - s0[0]))
                                == 0
                        }
                        Op::Line { .. } => false,
                    };
                let t = if flat {
                    let Op::Arc { to, .. } = edges[0] else {
                        unreachable!()
                    };
                    if to == s0 {
                        tracks.add("degenerate");
                        continue;
                    }
                    Track::straight(String::new(), *l, nm(*width, r), vec![s0, to])
                } else {
                    Track {
                        net: String::new(),
                        layer: *l,
                        width_nm: nm(*width, r),
                        points: Vec::new(),
                        path: Some(Contour { start: s0, edges }),
                        locked: false,
                    }
                };
                if b.tracks.insert(key, (nr.clone(), t)).is_some() {
                    tracks.add("duplicate");
                }
            }
            Prim::Via {
                c,
                diameter,
                hole,
                span,
                stack,
            } => {
                let Some(n) = pre.net else {
                    let ends = [CopperLayer::Top, CopperLayer::Bottom];
                    let own = nm(*diameter, r);
                    let (by, unused) =
                        via_stack(stack, own, &|id| layers.copper.get(&id).copied(), r);
                    let through = [0, 1].map(|i| layers.copper.get(&span[i]) == Some(&ends[i]));
                    // The prefix's tenting bits, top then bottom.
                    let tented = [0x20, 0x40].map(|bit| pre.flags & bit != 0);
                    let hole = crate::import::model::netless_via(
                        [nm(c[0], r), nm(c[1], r)],
                        nm(*hole, r),
                        own,
                        unused,
                        tented,
                    );
                    match hole {
                        Some((h, less)) if through == [true; 2] && by.is_empty() => {
                            if let Some(less) = less {
                                *lost.entry(less).or_default() += 1;
                            }
                            let key = Key::new(
                                "hole",
                                format!("via:{},{}:{}:{diameter}", c[0], c[1], h.drill_nm),
                            );
                            if b.holes.insert(key, (None, h)).is_some() {
                                vias.add("duplicate");
                            }
                        }
                        _ => vias.add("no_net"),
                    }
                    continue;
                };
                let Some(nr) = refs.get(&n) else {
                    vias.add("no_pad");
                    continue;
                };
                let (from, to) = (layers.copper.get(&span[0]), layers.copper.get(&span[1]));
                let (Some(from), Some(to)) = (from, to) else {
                    vias.add("layer");
                    continue;
                };
                let through = matches!(from, CopperLayer::Top) && matches!(to, CopperLayer::Bottom);
                // The stack's mode only when it isn't simple, so existing
                // keys keep their bytes.
                let mode = if stack.mode != 0 {
                    format!(":m{}", stack.mode)
                } else {
                    String::new()
                };
                let key = Key::new(
                    "via",
                    format!(
                        "{}:{},{}:{hole}:{diameter}:{}-{}{mode}",
                        net_name(n),
                        c[0],
                        c[1],
                        span[0],
                        span[1]
                    ),
                );
                // A via whose copper differs by layer isn't judged.
                if stack.mode == 0
                    && let Some(piece) = super::gap::Piece::disc(*c, *diameter)
                {
                    b.in_file.items.insert(key.clone(), piece);
                }
                if let Some(piece) = super::gap::Piece::disc(*c, *hole) {
                    b.in_file.drills.insert(key.clone(), piece);
                }
                let diameter_nm = nm(*diameter, r);
                // Its stack: only layers of its span hold a diameter.
                let (fi, ti) = (
                    layers.copper.values().filter(|l| **l < *from).count(),
                    layers.copper.values().filter(|l| **l <= *to).count(),
                );
                let span_of = |id: u8| {
                    let l = *layers.copper.get(&id)?;
                    let i = layers.copper.values().filter(|x| **x < l).count();
                    (fi <= i && i < ti).then_some(l)
                };
                let (by, unused) = via_stack(stack, diameter_nm, &span_of, r);
                let v = Via {
                    backdrill: None,
                    layers: by,
                    unused,
                    net: String::new(),
                    at: [nm(c[0], r), nm(c[1], r)],
                    drill_nm: nm(*hole, r),
                    diameter_nm,
                    from: (!through).then_some(*from),
                    to: (!through).then_some(*to),
                    locked: false,
                };
                if b.vias.insert(key, (nr.clone(), v)).is_some() {
                    vias.add("duplicate");
                }
            }
            _ => {}
        }
    }
    tracks.notes(source, "tracks", notes);
    vias.notes(source, "vias", notes);
    for ((field, why), count) in lost {
        notes.push(
            Note::warning(Code::ImportIgnored, source, "vias", why)
                .with("fields", [field])
                .with("count", count),
        );
    }
}

/// A layer named in text (`TOP`, `MID3`, `BOTTOM`, `PLANE2`) as its u8 id.
pub fn layer_named(name: &str) -> Option<u8> {
    let n = name.trim().to_ascii_uppercase();
    match n.as_str() {
        "TOP" => Some(1),
        "BOTTOM" => Some(32),
        _ => {
            if let Some(k) = n.strip_prefix("MID") {
                k.parse::<u8>()
                    .ok()
                    .filter(|k| (1..=30).contains(k))
                    .map(|k| k + 1)
            } else if let Some(k) = n.strip_prefix("PLANE") {
                k.parse::<u8>()
                    .ok()
                    .filter(|k| (1..=16).contains(k))
                    .map(|k| k + 38)
            } else {
                None
            }
        }
    }
}

/// The board's pours: `Polygons6`' solid polygons on copper (their poured
/// regions dropped: ryueda pours again), each plane with a net a pour of
/// the whole board, and split planes pours of their nets above it.
/// Relief and clearance are the rules' (`rules`).
fn pours(
    doc: &PcbDoc,
    layers: &Layers,
    refs: &BTreeMap<u16, crate::import::model::NetRef>,
    b: &mut crate::import::model::Board,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) {
    use crate::board::pour::{Connect, Islands, Pour};
    let mut left = Left::default();
    let mut hatched = 0;
    // Altium pours the lowest POURINDEX first, so it wins: priorities by
    // the indices' rank, not their values (gbpp's run 42 to 47 and, taken
    // from the polygon count, all came out 0: ryueda 11.F, round
    // gate-altium-1).
    let indices: std::collections::BTreeSet<i64> = doc
        .polygons
        .iter()
        .map(|p| p.int("POURINDEX").max(0))
        .collect();
    let count = indices.len() as i64;
    let rank = |pi: i64| indices.iter().position(|&x| x == pi.max(0)).unwrap_or(0) as i64;
    let mut split_layers: std::collections::BTreeSet<u8> = std::collections::BTreeSet::new();
    for (i, p) in doc.polygons.iter().enumerate() {
        let kind = p
            .get("POLYGONTYPE")
            .unwrap_or("Polygon")
            .trim()
            .to_ascii_lowercase();
        let Some(id) = p.get("LAYER").and_then(layer_named) else {
            left.add("mask_polygon");
            continue;
        };
        let Some(l) = layers.copper.get(&id) else {
            left.add("layer");
            continue;
        };
        let split = match kind.as_str() {
            "polygon" => false,
            "split plane" => true,
            _ => {
                left.add("polygon_type");
                continue;
            }
        };
        let Some(n) = p.get("NET").and_then(|v| v.trim().parse::<u16>().ok()) else {
            left.add("no_net");
            continue;
        };
        let Some(nr) = refs.get(&n) else {
            left.add("no_pad");
            continue;
        };
        let Some(contour) = contour_of(&outline_edges(p), r) else {
            left.add("degenerate");
            continue;
        };
        if !split
            && p.get("HATCHSTYLE")
                .is_some_and(|h| !h.trim().eq_ignore_ascii_case("Solid"))
        {
            hatched += 1;
        }
        if split {
            split_layers.insert(id);
        }
        let key = p
            .get("UNIQUEID")
            .filter(|u| !u.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{i}"));
        let priority = if split {
            1
        } else {
            count - rank(p.int("POURINDEX"))
        };
        b.pours.insert(
            Key::new("pour", key),
            (
                nr.clone(),
                Pour {
                    net: String::new(),
                    layer: *l,
                    contour: Some(contour),
                    cutouts: Vec::new(),
                    whole: false,
                    priority,
                    clearance_nm: None,
                    // Its least primitive, or its neck threshold where
                    // it removes necks (gbpp, #1549): the larger.
                    min_width_nm: ["MINPRIMLENGTH", "NECKWIDTHTHRESHOLD"]
                        .iter()
                        .filter(|k| {
                            **k == "MINPRIMLENGTH"
                                || p.get("REMOVENECKS")
                                    .is_some_and(|v| v.eq_ignore_ascii_case("TRUE"))
                        })
                        .filter_map(|k| p.get(k).and_then(pcb::length))
                        .map(|v| units::nm(v, r))
                        .filter(|v| *v > 0)
                        .max(),
                    connect: Connect::Thermal,
                    thermal: None,
                    spokes: None,
                    spoke_angle: None,
                    islands: if p
                        .get("REMOVEDEAD")
                        .is_none_or(|v| v.eq_ignore_ascii_case("TRUE"))
                    {
                        Islands::Remove
                    } else {
                        Islands::Keep
                    },
                },
            ),
        );
    }
    // Planes: a whole pour of the plane's net under its split planes.
    for (id, (net, pullback)) in &layers.planes {
        let l = layers.copper[id];
        let Some(net) = net else { continue };
        let found = doc.nets.iter().position(|x| {
            x.get("NAME")
                .is_some_and(|n| n.trim().eq_ignore_ascii_case(net.trim()))
        });
        let nr = found
            .and_then(|i| u16::try_from(i).ok())
            .and_then(|i| refs.get(&i));
        let Some(nr) = nr else {
            if !split_layers.contains(id) {
                notes.push(
                    Note::warning(
                        Code::ImportDropped,
                        source,
                        &format!("plane {}", id - 38),
                        &format!("a plane of {net}, a net no placed pad or rail is on"),
                    )
                    .with("reason", "plane_nets"),
                );
            }
            continue;
        };
        let mut pour = Pour::whole("", l);
        pour.priority = 0;
        b.pours.insert(
            Key::new("pour", format!("plane:{}", id - 38)),
            (nr.clone(), pour),
        );
        if *pullback > 0 {
            notes.push(
                Note::warning(
                    Code::ImportIgnored,
                    source,
                    &format!("plane {}", id - 38),
                    "a plane's pullback from the board's edge: ryueda's edge clearance rule holds it",
                )
                .with("field", "plane.pullback")
                .with("pullback_nm", *pullback),
            );
        }
    }
    if hatched > 0 {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                "pours",
                &format!("{hatched} hatched pours: ryueda pours solid"),
            )
            .with("reason", "hatched")
            .with("count", hatched),
        );
    }
    left.notes(source, "pours", notes);
}

/// A line or an arc (through its middle), nm.
type Piece = ([i64; 2], [i64; 2], Option<[i64; 2]>);

/// A fill's corners, turned about its middle, raw.
fn fill_corners(a: [i32; 2], b: [i32; 2], rotation: f64) -> Vec<[i64; 2]> {
    let c = [
        (f64::from(a[0]) + f64::from(b[0])) / 2.0,
        (f64::from(a[1]) + f64::from(b[1])) / 2.0,
    ];
    let h = [
        (f64::from(b[0]) - f64::from(a[0])) / 2.0,
        (f64::from(b[1]) - f64::from(a[1])) / 2.0,
    ];
    let t = rotation.to_radians();
    let (s, k) = (ryu_math::sin(t), ryu_math::cos(t));
    [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
        .iter()
        .map(|m| {
            let (x, y) = (m[0] * h[0], m[1] * h[1]);
            [
                (c[0] + x * k - y * s).round_ties_even() as i64,
                (c[1] + x * s + y * k).round_ties_even() as i64,
            ]
        })
        .collect()
}

/// A polygon of raw points as a contour of lines, nm.
fn poly_contour(pts: &[[i64; 2]], r: &mut Rounding) -> Option<crate::board::file::Contour> {
    let edges: Vec<Edge> = pts.iter().map(|p| Edge { at: *p, arc: None }).collect();
    contour_of(&edges, r)
}

/// A region's outline: its exact twin's (`ShapeBasedRegions6`, by its
/// place among `Regions6`) when the counts agree, else its vertices.
fn region_contour(
    doc: &PcbDoc,
    index: usize,
    outline: &[[f64; 2]],
    r: &mut Rounding,
) -> Option<crate::board::file::Contour> {
    let regions = doc.prims.iter().filter(|(s, ..)| *s == "Regions6").count();
    match doc.shape_regions.get(index) {
        Some(sr) if regions == doc.shape_regions.len() => contour_of(&region_edges(sr), r),
        _ => {
            let pts: Vec<[i64; 2]> = outline
                .iter()
                .map(|v| [v[0].round_ties_even() as i64, v[1].round_ties_even() as i64])
                .collect();
            poly_contour(&pts, r)
        }
    }
}

/// Whether an Altium layer id is a copper layer's: 1 to 32, the top, the
/// mid layers and the bottom, or 39 to 54, the internal planes.
fn is_copper(id: u8) -> bool {
    matches!(id, 1..=32 | 39..=54)
}

/// The layer copper of no net on Altium's layer `id` is drawn on, or why
/// it stays out; `None` for a layer that isn't copper. What is drawn on an
/// internal plane is its split, not copper.
fn drawn_on(layers: &Layers, id: u8) -> Option<Result<String, &'static str>> {
    if id == 74 {
        return Some(Err("multi_layer"));
    }
    if !is_copper(id) {
        return None;
    }
    Some(match layers.copper.get(&id) {
        _ if layers.planes.contains_key(&id) => Err("plane"),
        Some(l) => Ok(format!("copper.{}", l.short())),
        None => Err("layer"),
    })
}

/// The name of a special string (`.Rev`), whose value the source draws;
/// `None` for a text drawn as it is written.
fn special(text: &str) -> Option<&str> {
    let name = text.trim().strip_prefix('.')?;
    (name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_alphanumeric() || c == '_'))
    .then_some(name)
}

/// Why a text's outline as ryueda draws it isn't the source's: its font is
/// one the file only names, or it is a special string no parameter gives
/// (`.Print_Date`); `None` for a text in Altium's strokes.
fn drawn_here(font: u8, shape: &crate::footprint::Shape) -> Option<&'static str> {
    let crate::footprint::Shape::Text { text, .. } = shape else {
        return None;
    };
    match font {
        0 => {}
        2 => return Some("barcode"),
        _ => return Some("truetype"),
    }
    special(text).map(|_| "special_string")
}

/// The board's free shapes: copper fills and regions with a net as
/// pours of it (above every polygon, islands kept, noted
/// `import_shape_as_pour`), keep-outs (copper flagged 0x200 on its layer;
/// anything on the keep-out layer, 56, on every layer, its lines chained
/// into closed outlines), polygon cutouts as keepouts of pours, and
/// drawings on silk, mask and mechanical layers. Copper texts, and tracks
/// and arcs of no net, are copper drawings (#2175).
#[allow(clippy::too_many_arguments)]
fn shapes(
    doc: &PcbDoc,
    layers: &Layers,
    refs: &BTreeMap<u16, crate::import::model::NetRef>,
    mech: &super::pcblib::Mechanical,
    b: &mut crate::import::model::Board,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) {
    use super::pcblib::Prim;
    use crate::board::file::{Contour, Op};
    use crate::board::keepout::Keepout;
    use crate::footprint::{Graphic, Keep, Shape};
    let mut left = Left::default();
    // Copper of no net: drawn as copper, or said with why not.
    let mut undrawn = Left::default();
    // Whether it put one more on the board.
    let mut draw = |b: &mut crate::import::model::Board, id: u8, key: String, shape: Shape| {
        let layer = match drawn_on(layers, id) {
            Some(Ok(l)) => l,
            Some(Err(why)) => {
                undrawn.add(why);
                return false;
            }
            None => return false,
        };
        if crate::footprint::undrawable(&shape).is_some() {
            undrawn.add("undrawable");
            return false;
        }
        let key = Key::new("drawing", key);
        if b.drawings.insert(key, Graphic { layer, shape }).is_some() {
            undrawn.add("duplicate");
            return false;
        }
        true
    };
    let top = b.pours.values().map(|p| p.1.priority).max().unwrap_or(0) + 1;
    let nm = |v: i32, r: &mut Rounding| units::nm(i64::from(v), r);
    let short = |id: u8| layers.copper.get(&id).map(|l| l.short());
    let keepout = |b: &mut crate::import::model::Board,
                   key: String,
                   contour: Contour,
                   layer: String,
                   keeps: Vec<Keep>| {
        b.keepouts.insert(
            Key::new("keepout", key),
            Keepout {
                contour,
                layers: vec![layer],
                keeps,
                max_height_nm: None,
                side: None,
                mcad: None,
            },
        );
    };
    // Lines on the keep-out layer, chained into outlines (nm, mid).
    let mut ko_lines: Vec<Piece> = Vec::new();
    // Special strings no parameter gives, drawn as their names.
    let mut literal: BTreeMap<String, usize> = BTreeMap::new();
    // Copper texts that are a parameter's value: (name, value, layer).
    let mut valued: Vec<(String, String, String)> = Vec::new();
    let mut region_i = 0usize;
    for (storage, i, pre, p) in &doc.prims {
        let this_region = if *storage == "Regions6" {
            region_i += 1;
            region_i - 1
        } else {
            0
        };
        if pre.component.is_some() || pre.polygon.is_some() {
            continue;
        }
        let keepout_flag = pre.flags & 0x200 != 0;
        match p {
            Prim::Fill {
                layer,
                a,
                b: e,
                rotation,
            } => {
                let Some(c) = poly_contour(&fill_corners(*a, *e, *rotation), r) else {
                    continue;
                };
                if *layer == 56 || keepout_flag {
                    let l = if *layer == 56 {
                        Some("all".to_owned())
                    } else {
                        short(*layer)
                    };
                    if let Some(l) = l {
                        keepout(b, format!("fill:{i}"), c, l, vec![Keep::Copper]);
                    }
                    continue;
                }
                let Some(l) = layers.copper.get(layer) else {
                    continue;
                };
                let Some(nr) = pre.net.and_then(|n| refs.get(&n)) else {
                    left.add("free_copper");
                    continue;
                };
                b.pours.insert(
                    Key::new(
                        "pour",
                        format!("fill:{}:{},{}:{},{}", layer, a[0], a[1], e[0], e[1]),
                    ),
                    (nr.clone(), free_pour(c, *l, top)),
                );
                notes.push(shape_note(source, &format!("Fills6 {i}"), doc, pre.net, l));
            }
            Prim::Region {
                layer,
                params,
                outline,
                ..
            } => {
                if params.yes("ISBOARDCUTOUT") {
                    continue;
                }
                let Some(c) = region_contour(doc, this_region, outline, r) else {
                    continue;
                };
                let kind = params.int("KIND");
                if *layer == 56 || keepout_flag {
                    let l = if *layer == 56 {
                        Some("all".to_owned())
                    } else {
                        short(*layer)
                    };
                    if let Some(l) = l {
                        keepout(b, format!("region:{i}"), c, l, vec![Keep::Copper]);
                    }
                    continue;
                }
                let Some(l) = layers.copper.get(layer) else {
                    continue;
                };
                if kind == 1 {
                    // A polygon cutout: no pour there.
                    keepout(b, format!("cutout:{i}"), c, l.short(), vec![Keep::Pours]);
                    continue;
                }
                if kind != 0 {
                    left.add("region_kind");
                    continue;
                }
                let Some(nr) = pre.net.and_then(|n| refs.get(&n)) else {
                    left.add("free_copper");
                    continue;
                };
                b.pours.insert(
                    Key::new("pour", format!("region:{i}")),
                    (nr.clone(), free_pour(c, *l, top)),
                );
                notes.push(shape_note(
                    source,
                    &format!("Regions6 {i}"),
                    doc,
                    pre.net,
                    l,
                ));
            }
            Prim::Track {
                layer,
                a,
                b: e,
                width,
            } => {
                let pa = [nm(a[0], r), nm(a[1], r)];
                let pb = [nm(e[0], r), nm(e[1], r)];
                if *layer == 56 {
                    ko_lines.push((pa, pb, None));
                } else if keepout_flag {
                    if let Some(l) = short(*layer) {
                        let raw = |v: [i32; 2]| [i64::from(v[0]), i64::from(v[1])];
                        let band = super::pcblib::band(raw(*a), raw(*e), i64::from(*width));
                        if let Some(c) = poly_contour(&band, r) {
                            keepout(b, format!("track:{i}"), c, l, vec![Keep::Copper]);
                        }
                    }
                } else if drawn_on(layers, *layer).is_some() {
                    if pre.net.is_none() {
                        let shape = Shape::Line {
                            start: pa,
                            end: pb,
                            width_nm: nm(*width, r),
                        };
                        let key =
                            format!("track:{layer}:{},{}:{},{}:{width}", a[0], a[1], e[0], e[1]);
                        draw(b, *layer, key, shape);
                    }
                } else if let (Some(l), _) = super::pcblib::layer_of(*layer, true, mech)
                    && crate::board::drawing::layer_ok(&l)
                {
                    b.drawings.insert(
                        Key::new(
                            "drawing",
                            format!("track:{layer}:{},{}:{},{}", a[0], a[1], e[0], e[1]),
                        ),
                        Graphic {
                            layer: l,
                            shape: Shape::Line {
                                start: pa,
                                end: pb,
                                width_nm: nm(*width, r),
                            },
                        },
                    );
                }
            }
            Prim::Arc {
                layer,
                c,
                radius,
                start,
                end,
                width,
            } => {
                let cc = [i64::from(c[0]), i64::from(c[1])];
                let rad = i64::from(*radius);
                let span = (end - start).rem_euclid(360.0);
                let span = if span == 0.0 { 360.0 } else { span };
                let at = |d: f64, r: &mut Rounding| {
                    let p = on_circle(cc, rad, d);
                    [units::nm(p[0], r), units::nm(p[1], r)]
                };
                if *layer == 56 {
                    ko_lines.push((
                        at(*start, r),
                        at(start + span, r),
                        Some(at(start + span / 2.0, r)),
                    ));
                } else if !keepout_flag {
                    let shape = if span >= 360.0 {
                        Shape::Circle {
                            center: [nm(c[0], r), nm(c[1], r)],
                            radius_nm: nm(*radius, r),
                            width_nm: nm(*width, r),
                            fill: false,
                        }
                    } else {
                        Shape::Arc {
                            start: at(*start, r),
                            mid: at(start + span / 2.0, r),
                            end: at(start + span, r),
                            width_nm: nm(*width, r),
                        }
                    };
                    let key = format!("arc:{layer}:{},{}:{radius}:{start}:{end}", c[0], c[1]);
                    if drawn_on(layers, *layer).is_some() {
                        if pre.net.is_none() {
                            // Too short to bend at nm: a line.
                            let shape = match shape {
                                Shape::Arc {
                                    start,
                                    end,
                                    width_nm,
                                    ..
                                } if crate::footprint::undrawable(&shape).is_some() => {
                                    Shape::Line {
                                        start,
                                        end,
                                        width_nm,
                                    }
                                }
                                s => s,
                            };
                            draw(b, *layer, format!("{key}:{width}"), shape);
                        }
                    } else if let (Some(l), _) = super::pcblib::layer_of(*layer, true, mech)
                        && crate::board::drawing::layer_ok(&l)
                    {
                        b.drawings
                            .insert(Key::new("drawing", key), Graphic { layer: l, shape });
                    }
                }
            }
            Prim::Text {
                layer,
                at,
                height,
                rotation,
                stroke,
                text,
                wide,
                mirrored,
                font,
                ..
            } => {
                let t = u32::try_from(*wide)
                    .ok()
                    .and_then(|w| doc.wide.get(&w))
                    .cloned()
                    .unwrap_or_else(|| text.clone());
                if t.trim().is_empty() {
                    continue;
                }
                // Its place in the source, whatever its value reads: an
                // update finds the string again by it.
                let key = format!("text:{layer}:{},{}:{t}", at[0], at[1]);
                // A string that names a project parameter draws its value
                // (#2330), nothing where that is empty.
                let value = special(&t).map(|n| (n, doc.parameters.get(&n.to_lowercase())));
                let unread = matches!(value, Some((_, None))).then(|| t.trim().to_owned());
                let named = matches!(value, Some((_, Some(_)))).then(|| t.trim().to_owned());
                let t = match value {
                    Some((_, Some(v))) if v.trim().is_empty() => continue,
                    Some((_, Some(v))) => v.clone(),
                    _ => t,
                };
                // On copper as on silk (#2175).
                let on = drawn_on(layers, *layer);
                let l = match &on {
                    Some(l) => Some(l.clone().unwrap_or_default()),
                    None => super::pcblib::layer_of(*layer, true, mech)
                        .0
                        .filter(|l| crate::board::drawing::layer_ok(l)),
                };
                if let Some(l) = l {
                    let h = nm(*height, r);
                    let stroke = nm(*stroke, r);
                    // Altium's height is the box's outer height; ryueda's
                    // size the stroke's centreline, and its place the box's
                    // centre where Altium's is its corner (#1685).
                    let s = (h - stroke).max(stroke);
                    let rot = units::mdeg(*rotation, r);
                    let corner = [nm(at[0], r), nm(at[1], r)];
                    let centre =
                        crate::board::text::from_corner(&t, corner, rot, [s, h], *mirrored);
                    // Turned as the string itself is mirrored, whatever its
                    // layer; the flag written only where the string isn't
                    // its layer's way (bottom silk reads mirrored, #1814).
                    let drawn = drawn_rotation(rot, *mirrored);
                    let own = (*mirrored != l.ends_with(".bottom")).then_some(*mirrored);
                    let value = named.map(|n| (n, t.clone(), l.clone()));
                    let shape = Shape::Text {
                        text: t,
                        at: centre,
                        rotation_mdeg: drawn,
                        size_nm: [s, s],
                        thickness_nm: stroke,
                        hidden: false,
                        mirrored: own,
                        justify: None,
                        outline: None,
                    };
                    let drawn = if on.is_some() {
                        let why = drawn_here(*font, &shape);
                        let drawn = draw(b, *layer, key.clone(), shape);
                        if drawn && let Some(why) = why {
                            // `areas::texts_said` names it, kept or not.
                            b.approximate.insert(Key::new("drawing", key), why);
                        } else if drawn && let Some(v) = value {
                            valued.push(v);
                        }
                        drawn
                    } else {
                        b.drawings
                            .insert(Key::new("drawing", key), Graphic { layer: l, shape });
                        true
                    };
                    if drawn && let Some(name) = unread {
                        *literal.entry(name).or_default() += 1;
                    }
                }
            }
            _ => {}
        }
    }
    // The keep-out layer's lines into closed outlines (ends within 1 µm
    // join, as 11.A's outlines do).
    let near =
        |p: [i64; 2], q: [i64; 2]| (p[0] - q[0]).abs() <= 1_000 && (p[1] - q[1]).abs() <= 1_000;
    let mut open = ko_lines;
    let mut k = 0;
    while let Some((a, e, mid)) = open.pop() {
        let start = a;
        let mut end = e;
        let mut edges = vec![match mid {
            Some(m) => Op::Arc { mid: m, to: e },
            None => Op::Line { to: e },
        }];
        let mut closed = near(end, start);
        while !closed {
            let Some(j) = open
                .iter()
                .position(|(p, q, _)| near(*p, end) || near(*q, end))
            else {
                break;
            };
            let (p, q, m) = open.remove(j);
            let to = if near(p, end) { q } else { p };
            edges.push(match m {
                Some(m) => Op::Arc { mid: m, to },
                None => Op::Line { to },
            });
            end = to;
            closed = near(end, start);
        }
        if closed && edges.len() >= 2 {
            if let Some(last) = edges.last_mut() {
                match last {
                    Op::Line { to } | Op::Arc { to, .. } => *to = start,
                }
            }
            k += 1;
            keepout(
                b,
                format!("keepout:{k}"),
                Contour { start, edges },
                "all".into(),
                vec![Keep::Copper],
            );
        } else {
            left.add("open_keepout");
        }
    }
    if !doc.dimensions.is_empty() {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                "dimensions",
                &format!(
                    "{} dimensions: ryueda's boards don't hold them",
                    doc.dimensions.len()
                ),
            )
            .with("reason", "dimension")
            .with("count", doc.dimensions.len()),
        );
    }
    if !literal.is_empty() {
        let names: Vec<&String> = literal.keys().collect();
        notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                "special strings",
                &format!(
                    "{}: the project has no parameter of the name, so ryueda draws the name where Altium draws a value",
                    names.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ")
                ),
            )
            .with("reason", "special_string")
            .with("fields", &names)
            .with("count", literal.values().sum::<usize>()),
        );
    }
    if !valued.is_empty() {
        let named: Vec<String> = valued
            .iter()
            .map(|(name, value, layer)| format!("{value:?} on {layer} ({name})"))
            .collect();
        let texts: Vec<serde_json::Value> = valued
            .iter()
            .map(|(name, value, layer)| {
                serde_json::json!({"text": value, "layer": layer, "name": name})
            })
            .collect();
        notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                "copper special strings",
                &format!(
                    "drawn as copper, on the board and in its fabrication files: {}. Each is the project's parameter of that name; a sheet's own parameter of the same name isn't read",
                    named.join(", ")
                ),
            )
            .with("reason", "special_string_value")
            .with("count", valued.len())
            .with("texts", texts),
        );
    }
    left.notes(source, "shapes", notes);
    undrawn.notes(source, "copper drawings", notes);
}

/// A pour of free copper: its shape, above every polygon, islands kept,
/// pads joined solid.
fn free_pour(
    contour: crate::board::file::Contour,
    layer: CopperLayer,
    priority: i64,
) -> crate::board::pour::Pour {
    use crate::board::pour::{Connect, Islands, Pour};
    Pour {
        net: String::new(),
        layer,
        contour: Some(contour),
        cutouts: Vec::new(),
        whole: false,
        priority,
        clearance_nm: None,
        min_width_nm: None,
        connect: Connect::Solid,
        thermal: None,
        spokes: None,
        spoke_angle: None,
        islands: Islands::Keep,
    }
}

/// `import_shape_as_pour` for one shape.
fn shape_note(
    source: &str,
    item: &str,
    doc: &PcbDoc,
    net: Option<u16>,
    layer: &CopperLayer,
) -> Note {
    let net = net
        .and_then(|n| doc.nets.get(usize::from(n)))
        .and_then(|p| p.get("NAME"))
        .unwrap_or("")
        .to_owned();
    Note::warning(
        Code::ImportShapeAsPour,
        source,
        item,
        &format!("copper of {net} drawn as a shape: a pour of its net"),
    )
    .with("net", &net)
    .with("layer", layer.short())
}

/// Altium's model checksum: Σ byte[i] × (i = 0 ? 1 : i) mod 2³² over the
/// inflated STEP (AltiumSharp `PcbModel.cs` 76–87; checked on the pinned
/// boards' models).
pub fn model_checksum(bytes: &[u8]) -> u32 {
    let mut sum: u32 = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let w = if i == 0 { 1 } else { i as u32 };
        sum = sum.wrapping_add(u32::from(b).wrapping_mul(w));
    }
    sum
}

/// An embedded model by its `ID`: its STEP inflated (bounded as 11.C's
/// are) and its name, its checksum checked; `None` when the board has no
/// such model or doesn't embed it.
pub fn model_of(doc: &PcbDoc, id: &str, source: &str) -> Option<Result<(Vec<u8>, String), Error>> {
    let (i, m) = doc
        .models
        .iter()
        .enumerate()
        .find(|(_, m)| m.get("ID").is_some_and(|x| x.eq_ignore_ascii_case(id)))?;
    if m.get("EMBED")
        .is_some_and(|v| v.eq_ignore_ascii_case("FALSE"))
    {
        return None;
    }
    let z = doc.model_streams.get(&i)?;
    let stream = format!("Models/{i}");
    Some((|| {
        let bytes = super::inflate(&stream, z, super::pcblib::MODEL_LIMIT)
            .map_err(|b| b.error(std::path::Path::new(source)))?;
        if let Some(want) = m.get("CHECKSUM").and_then(|v| v.trim().parse::<i64>().ok())
            && model_checksum(&bytes) != want as u32
        {
            return Err(Error::new(
                Code::ImportUnreadable,
                format!(
                    "{source}: model {} doesn't match its checksum",
                    m.get("NAME").unwrap_or(id)
                ),
            )
            .with("path", source)
            .with("stream", &stream)
            .with("reason", "model_checksum"));
        }
        Ok((bytes, m.get("NAME").unwrap_or("model").to_owned()))
    })())
}

/// The board's components no schematic part is, made parts of the
/// design's root through [`crate::import::board_only::add`], each pad's
/// net by its number. Their occurrences by index.
#[allow(clippy::too_many_arguments)]
fn board_only(
    doc: &PcbDoc,
    unlinked: &[usize],
    keys: &BTreeMap<usize, (String, crate::board::file::PartFields)>,
    footprints: &BTreeMap<String, (crate::footprint::Footprint, Vec<super::pcblib::BodyRef>)>,
    design: &mut crate::import::model::Design,
    generated: &mut crate::import::model::Library,
    source: &str,
    notes: &mut Vec<Note>,
) -> BTreeMap<usize, Vec<Key>> {
    use crate::import::board_only::{Part, add};
    let des = designators(doc);
    let mut parts = Vec::new();
    let mut index = Vec::new();
    for &ci in unlinked {
        let c = &doc.components[ci];
        let Some((fk, _)) = keys.get(&ci) else {
            continue;
        };
        let Some((fp, _)) = footprints.get(fk) else {
            continue;
        };
        let numbers: Vec<String> = fp
            .pads
            .values()
            .filter_map(|p| p.number.clone())
            .filter(|n| !n.is_empty())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut nets = BTreeMap::new();
        for (_, _, pre, p) in &doc.prims {
            let (super::pcblib::Prim::Pad(pd), Some(n)) = (p, pre.net) else {
                continue;
            };
            if pre.component != Some(u16::try_from(ci).unwrap_or(u16::MAX)) || pd.name.is_empty() {
                continue;
            }
            let Some(name) = doc.nets.get(usize::from(n)).and_then(|x| x.get("NAME")) else {
                continue;
            };
            nets.insert(pd.name.clone(), name.to_owned());
        }
        parts.push(Part {
            uid: c
                .get("UNIQUEID")
                .filter(|u| !u.is_empty())
                .map_or_else(|| format!("c{ci}"), str::to_owned),
            refdes: des.get(&ci).cloned().unwrap_or_default(),
            value: c.get("COMMENT").unwrap_or("").to_owned(),
            footprint: fk.clone(),
            footprint_name: fp.name.clone(),
            numbers,
            nets,
        });
        index.push(ci);
    }
    index
        .into_iter()
        .zip(add(&parts, design, generated, source, notes))
        .collect()
}

/// A board mapped: the model's board, its footprints in library form
/// (with their bodies), and each placed component's footprint by its
/// component key.
pub struct Mapped {
    pub board: crate::import::model::Board,
    pub footprints: BTreeMap<String, (crate::footprint::Footprint, Vec<super::pcblib::BodyRef>)>,
    pub footprint_of: BTreeMap<Key, String>,
    /// Board-only parts' generated symbols and library components.
    pub generated: crate::import::model::Library,
}

/// The board mapped onto the model, its components joined to the design
/// (a part of the board's own for each the schematic lacks).
pub fn map(
    doc: &PcbDoc,
    source: &str,
    sch: &Sch,
    design: &mut crate::import::model::Design,
    mech: &super::pcblib::Mechanical,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) -> Result<Mapped, Error> {
    let layers = layers(&doc.board, source, notes, r)?;
    let (outline, cutouts) = outline(doc, source, r)?;
    let (mut occ, unlinked) = placements(doc, sch, design, source, notes)?;
    let name = source
        .rsplit('/')
        .next()
        .unwrap_or(source)
        .rsplit_once('.')
        .map_or(source, |(s, _)| s)
        .to_owned();
    let (footprints, keys) = footprints(doc, &name, mech, notes, r)?;
    let mut generated = crate::import::model::Library::default();
    occ.extend(board_only(
        doc,
        &unlinked,
        &keys,
        &footprints,
        design,
        &mut generated,
        source,
        notes,
    ));
    let copper = layers
        .stackup
        .as_ref()
        .map_or(layers.copper.len(), Stackup::copper);
    let mut b = crate::import::model::Board {
        name,
        outline,
        cutouts,
        stackup: layers.stackup.clone(),
        preset: crate::board::preset::base_for(copper),
        rules: Default::default(),
        class_rules: BTreeMap::new(),
        scoped: BTreeMap::new(),
        severity: BTreeMap::new(),
        checks_off: Vec::new(),
        part_classes: BTreeMap::new(),
        match_groups: BTreeMap::new(),
        rooms: BTreeMap::new(),
        placements: BTreeMap::new(),
        tracks: BTreeMap::new(),
        vias: BTreeMap::new(),
        holes: BTreeMap::new(),
        pours: BTreeMap::new(),
        keepouts: BTreeMap::new(),
        drawings: BTreeMap::new(),
        in_pours: BTreeMap::new(),
        approximate: BTreeMap::new(),
        in_file: Default::default(),
        via_in_pad_from: None,
    };
    let refs = net_refs(doc, &occ, &design.rails);
    free_copper(doc, &layers, &refs, &mut b, source, notes, r);
    crate::import::model::offer_blind_vias(&mut b, source, notes);
    pours(doc, &layers, &refs, &mut b, source, notes, r);
    shapes(doc, &layers, &refs, mech, &mut b, source, notes, r);
    let ring_rule = super::rules::apply(doc, design, &mut b, &refs, source, notes, r);
    // A source that states no MinimumAnnularRing rule: the preset is no
    // stricter than the source's own plated pads, and the import says so
    // (ryueda 11.F, round gate-altium-1 and the review of PR #1598).
    if !ring_rule
        && let Some(ring) = footprints
            .values()
            .filter_map(|(f, _)| super::pcblib::least_ring(f))
            // A netless via's ring is judged as a plated hole's.
            .chain(
                b.holes
                    .values()
                    .filter_map(|(_, h)| Some((h.pad_nm? - h.drill_nm) / 2)),
            )
            .min()
        && ring < b.preset.annular_ring_min_nm
    {
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                source,
                "MinimumAnnularRing",
                &format!(
                    "the source states no pad annular-ring rule: the preset's pad ring is its own plated pads' least, {ring} nm, not {} nm",
                    b.preset.annular_ring_min_nm
                ),
            )
            .with("constraint", "pad ring")
            .with("reason", "not_in_source"),
        );
        b.preset.annular_ring_min_nm = ring;
    }
    // Shapes ryueda's boards refuse (Altium draws pours that touch
    // themselves, cutouts past the outline): left out, counted.
    let mut left = Left::default();
    b.pours.retain(|_, (_, p)| {
        let ok = p.contour.as_ref().is_none_or(contour_ok);
        if !ok {
            left.add("contour");
        }
        ok
    });
    b.keepouts.retain(|_, k| {
        let ok = contour_ok(&k.contour);
        if !ok {
            left.add("contour");
        }
        ok
    });
    let outline = b.outline.clone();
    b.cutouts.retain(|c| {
        let ok = contour_ok(c) && ring_inside(&outline, c);
        if !ok {
            left.add("cutout");
        }
        ok
    });
    left.notes(source, "shapes", notes);
    let mut footprint_of = BTreeMap::new();
    for (ci, path) in &occ {
        let mut pl = placement(&doc.components[*ci], r);
        if let Some((k, fields)) = keys.get(ci) {
            pl.fields = fields.clone();
            footprint_of
                .entry(path.last().expect("a component").clone())
                .or_insert_with(|| k.clone());
        }
        b.placements.insert(path.clone(), pl);
    }
    b.in_file.read_pads(doc, &occ);
    b.in_file.read_rules(doc);
    Ok(Mapped {
        board: b,
        footprints,
        footprint_of,
        generated,
    })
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
    fn an_id_another_sheet_holds_names_the_one_part_drawn_on_both() {
        // `a` draws units of U1 and U2, `b` and `c` their others; `b` also
        // draws U3 alone.
        let ck = |n: &str| Key::new("component", n);
        let drawn = [
            ("a", vec![("U1", "A1"), ("U2", "A2")]),
            ("b", vec![("U1", "B1"), ("U3", "B3"), ("U2", "BOTH")]),
            ("c", vec![("U1", "BOTH")]),
        ];
        let mut files = crate::kicad::hier::Files {
            name: "t".into(),
            root: "a".into(),
            sheets: BTreeMap::new(),
            symbols: BTreeMap::new(),
        };
        let mut placed = Placed::new();
        let mut index = BTreeMap::new();
        for (f, units) in &drawn {
            files.sheets.insert((*f).into(), Default::default());
            for (i, (part, uid)) in units.iter().enumerate() {
                placed
                    .entry((*f).into())
                    .or_default()
                    .push((ck(part), None, i));
                index.insert(((*f).to_owned(), (*uid).to_owned()), ck(part));
            }
        }
        let sch = Sch {
            files: &files,
            placed: &placed,
        };
        let found = |uid: &str| sch.occurrence(&index, &format!("\\{uid}"), "");
        assert_eq!(found("A1"), Some(vec![ck("U1")]), "its own sheet's");
        assert_eq!(found("B1"), Some(vec![ck("U1")]), "another sheet's unit");
        assert_eq!(found("B3"), None, "a part `a` doesn't draw");
        assert_eq!(found("BOTH"), None, "U1's and U2's: neither");
        assert_eq!(found("GONE"), None);
    }

    #[test]
    fn a_turn_of_any_size_neither_overflows_nor_panics() {
        for (turn, want) in [
            ("-1E300", None),
            ("1E300", None),
            ("NaN", Some(0.0)),
            ("-90", Some(270.0)),
            ("450", Some(90.0)),
        ] {
            let f = Frame::of(&props(&[
                ("X", "1mil"),
                ("Y", "1mil"),
                ("ROTATION", turn),
                ("LAYER", "BOTTOM"),
            ]));
            assert!((0.0..360.0).contains(&f.rot), "{turn}: {}", f.rot);
            if let Some(w) = want {
                assert_eq!(f.rot, w, "{turn}");
            }
            let _ = f.local([2e9, -2e9]);
            let _ = f.local_i([i32::MAX, i32::MIN]);
        }
    }

    #[test]
    fn a_placed_footprint_lands_where_altium_placed_it_on_either_side() {
        // The owner's minimal-clean: R2 on the bottom at (2200.7874,
        // 1826.7717) mil turned 180°, its pad 1 at 2220.4724 mil, pad 2 at
        // 2181.1024. Taken back to the footprint's frame and placed again
        // as ryueda places (`Place`), each pad is where Altium put it, on
        // either side and at any quarter turn.
        for (layer, turn) in [
            ("BOTTOM", "180"),
            ("BOTTOM", "90"),
            ("BOTTOM", "0"),
            ("TOP", "180"),
            ("TOP", "270"),
        ] {
            let c = props(&[
                ("X", "2200.7874mil"),
                ("Y", "1826.7717mil"),
                ("ROTATION", turn),
                ("LAYER", layer),
            ]);
            let frame = Frame::of(&c);
            let mut r = Rounding::default();
            let pl = placement(&c, &mut r);
            let place = ryu_board::geom::Place {
                at: ryu_board::geom::Point::new(0, 0),
                rot: ryu_board::geom::Mdeg::new(pl.rotation_mdeg),
                mirror: pl.side == crate::board::file::PlacementSide::Bottom,
                scale: None,
            };
            for pad in [[22_204_724_i64, 18_267_717_i64], [21_811_024, 18_300_000]] {
                let local = frame.local([pad[0] as f64, pad[1] as f64]);
                let back = place.point(ryu_board::geom::Point::new(
                    local[0].round() as i64,
                    local[1].round() as i64,
                ));
                let want = [pad[0] - frame.at[0], pad[1] - frame.at[1]];
                assert_eq!([back.x, back.y], want, "{layer} {turn}°");
            }
        }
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

    /// A placement's forward map: `at + R(rot)·M·local`.
    fn place(f: &Frame, l: [f64; 2]) -> [i32; 2] {
        let m = if f.bottom { [l[0], -l[1]] } else { l };
        let t = f.rot.to_radians();
        let (s, c) = (ryu_math::sin(t), ryu_math::cos(t));
        [
            (f.at[0] as f64 + m[0] * c - m[1] * s).round() as i32,
            (f.at[1] as f64 + m[0] * s + m[1] * c).round() as i32,
        ]
    }

    #[test]
    fn placed_primitives_come_back_to_one_footprint() {
        use crate::altium::pcblib::Prim;
        // An L of two overlay tracks, asymmetric.
        let local = [
            ([0.0, 0.0], [100_000.0, 0.0]),
            ([0.0, 0.0], [0.0, 50_000.0]),
        ];
        let frames = [
            Frame {
                at: [1_000_000, 2_000_000],
                rot: 0.0,
                bottom: false,
            },
            Frame {
                at: [3_000_000, 2_000_000],
                rot: 90.0,
                bottom: false,
            },
            Frame {
                at: [5_000_000, 2_000_000],
                rot: 30.0,
                bottom: true,
            },
        ];
        let mut got = Vec::new();
        for f in &frames {
            let layer = if f.bottom { 34 } else { 33 };
            let mut out = Vec::new();
            for (a, b) in local {
                let p = Prim::Track {
                    layer,
                    a: place(f, a),
                    b: place(f, b),
                    width: 1_000,
                };
                out.push(local_prim(&p, f, &BTreeMap::new(), &BTreeMap::new()));
            }
            got.push(out);
        }
        for g in &got[1..] {
            for (a, b) in g.iter().zip(&got[0]) {
                let (
                    Prim::Track {
                        a: a1,
                        b: b1,
                        layer: l1,
                        ..
                    },
                    Prim::Track {
                        a: a2,
                        b: b2,
                        layer: l2,
                        ..
                    },
                ) = (a, b)
                else {
                    panic!()
                };
                assert_eq!(l1, l2, "the bottom's overlay is the footprint's top");
                for (p, q) in [(a1, a2), (b1, b2)] {
                    assert!(
                        (p[0] - q[0]).abs() <= 1 && (p[1] - q[1]).abs() <= 1,
                        "{p:?} {q:?}"
                    );
                }
            }
        }
        // Angles: a pad at 120° on a part turned 30° is at 90° top, at
        // −90° (270°) bottom.
        assert_eq!(
            Frame {
                at: [0, 0],
                rot: 30.0,
                bottom: false
            }
            .angle(120.0),
            90.0
        );
        assert_eq!(
            Frame {
                at: [0, 0],
                rot: 30.0,
                bottom: true
            }
            .angle(120.0),
            270.0
        );
    }

    /// #1814: Altium's bottom string reads mirrored, then turned (its
    /// first glyph toward `R(θ)·(+1, 0)` from its centre: the mirrored
    /// string runs leftward from its lower-right corner); a top string's
    /// first glyph lies toward `R(θ)·(−1, 0)`. "W." has its ink in its
    /// first glyph, so the ink's mean says which end that is.
    #[test]
    fn a_bottom_strings_first_glyph_is_where_altium_turns_it() {
        use crate::footprint::{Graphic, Shape as Drawn};
        let ink = |layer: &str, rot: i64| {
            let g = Graphic {
                layer: layer.into(),
                shape: Drawn::Text {
                    text: "W.".into(),
                    at: [0, 0],
                    rotation_mdeg: drawn_rotation(rot, layer.ends_with(".bottom")),
                    size_nm: [1_000_000, 1_000_000],
                    thickness_nm: 150_000,
                    hidden: false,
                    mirrored: None,
                    justify: None,
                    outline: None,
                },
            };
            let (shape, _) = crate::board::drawing::shape(&g).unwrap();
            let (mut x, mut y, mut n) = (0.0, 0.0, 0.0);
            for part in &shape.parts {
                let one = ryu_board::shape::Shape {
                    parts: vec![part.clone()],
                    ..Default::default()
                };
                if let Some(b) = one.bounds() {
                    x += (b.min.x + b.max.x) as f64 / 2.0;
                    y += (b.min.y + b.max.y) as f64 / 2.0;
                    n += 1.0;
                }
            }
            [x / n, y / n]
        };
        for (deg, c, s) in [
            (0i64, 1.0, 0.0),
            (90, 0.0, 1.0),
            (180, -1.0, 0.0),
            (270, 0.0, -1.0),
        ] {
            let bottom = ink("silk.bottom", deg * 1000);
            assert!(
                bottom[0] * c + bottom[1] * s > 0.0,
                "bottom at {deg}°: ink {bottom:?}"
            );
            let top = ink("silk.top", deg * 1000);
            assert!(top[0] * c + top[1] * s < 0.0, "top at {deg}°: ink {top:?}");
        }
    }

    /// A footprint's text placed on top and on the bottom comes back to one
    /// centre (#1685). Altium places a string by its box's lower left, or
    /// its lower right when mirrored, as a bottom part's text is; the
    /// bottom part's frame is the board's mirror image, so `local_prim`
    /// says so (`flipped`) and the box hangs from that corner.
    /// #1814: a footprint's text and fields keep their own mirror in the
    /// footprint's front form: MIRROR on a part's own text is `true`; a
    /// bottom part's mirrored text (its mirror-image frame, `flipped`) is
    /// the front's plain text, and says nothing.
    #[test]
    fn a_footprints_text_keeps_its_own_mirror() {
        use crate::altium::pcblib::{Mechanical, Noted, Prim, Raw, to_footprint};
        use crate::footprint::Shape;
        let text = |s: &str, mirrored: bool, flipped: bool, designator: bool| Prim::Text {
            layer: 33,
            at: [0, 0],
            height: 393_700,
            rotation: 0.0,
            stroke: 1_000,
            wide: -1,
            text: s.into(),
            mirrored,
            comment: false,
            designator,
            flipped,
            font: 0,
        };
        for (mirrored, flipped, want) in [
            (true, false, Some(true)),
            (false, false, None),
            (true, true, None),
            (false, true, Some(true)),
        ] {
            let raw = Raw {
                name: "X".into(),
                params: Props::default(),
                wide: Vec::new(),
                prims: vec![
                    text("AB", mirrored, flipped, false),
                    text(".Designator", mirrored, flipped, true),
                ],
            };
            let (fp, _) = to_footprint(
                &raw,
                &Mechanical::default(),
                &mut Rounding::default(),
                &mut Noted::default(),
            )
            .unwrap();
            let t = fp.graphics.values().find_map(|g| match &g.shape {
                Shape::Text { mirrored, .. } => Some(*mirrored),
                _ => None,
            });
            assert_eq!(t, Some(want), "text {mirrored} {flipped}");
            let r = fp.fields.reference.as_ref().map(|f| f.mirrored);
            assert_eq!(r, Some(want), "field {mirrored} {flipped}");
        }
    }

    #[test]
    fn a_placed_texts_corner_comes_back_to_one_centre() {
        use crate::altium::pcblib::{Mechanical, Noted, Prim, Raw, to_footprint};
        use crate::footprint::Shape;
        // In the footprint: "AB" centred at (40, 20) mil, reading at 90°,
        // 1 mm high outside (393,700 units) with a 1,000-unit stroke.
        let (h, stroke) = (393_700i32, 1_000i32);
        let size = (f64::from(h - stroke) * 127.0 / 50.0).round() as i64;
        let l = crate::board::text::drawn_width("AB", size) as f64 * 50.0 / 127.0;
        let (c, th) = ([400_000.0, 200_000.0], 90.0f64);
        let centres: Vec<[i64; 2]> = [
            Frame {
                at: [1_000_000, 2_000_000],
                rot: 0.0,
                bottom: false,
            },
            Frame {
                at: [5_000_000, 2_000_000],
                rot: 90.0,
                bottom: true,
            },
        ]
        .iter()
        .map(|f| {
            // The board's text: its turn, and its box's corner from its
            // board centre (lower left, or lower right mirrored).
            let tb = if f.bottom { f.rot - th } else { th + f.rot };
            let cb = place(f, c);
            let (s, co) = (
                ryu_math::sin(tb.to_radians()),
                ryu_math::cos(tb.to_radians()),
            );
            let v = [
                if f.bottom { l / 2.0 } else { -l / 2.0 },
                -f64::from(h) / 2.0,
            ];
            let corner = [
                (f64::from(cb[0]) + v[0] * co - v[1] * s).round() as i32,
                (f64::from(cb[1]) + v[0] * s + v[1] * co).round() as i32,
            ];
            let p = Prim::Text {
                layer: if f.bottom { 34 } else { 33 },
                at: corner,
                height: h,
                rotation: tb.rem_euclid(360.0),
                stroke,
                wide: -1,
                text: "AB".into(),
                mirrored: f.bottom,
                comment: false,
                designator: false,
                flipped: false,
                font: 0,
            };
            let raw = Raw {
                name: "X".into(),
                params: Props::default(),
                wide: Vec::new(),
                prims: vec![local_prim(&p, f, &BTreeMap::new(), &BTreeMap::new())],
            };
            let (fp, _) = to_footprint(
                &raw,
                &Mechanical::default(),
                &mut Rounding::default(),
                &mut Noted::default(),
            )
            .unwrap();
            let Some(Shape::Text {
                at, rotation_mdeg, ..
            }) = fp.graphics.values().next().map(|g| &g.shape)
            else {
                panic!("{fp:?}")
            };
            assert_eq!(*rotation_mdeg, 90_000, "{f:?}");
            *at
        })
        .collect();
        let want = [1_016_000, 508_000];
        for got in &centres {
            assert!(
                (got[0] - want[0]).abs() <= 10 && (got[1] - want[1]).abs() <= 10,
                "{centres:?}, not {want:?}"
            );
        }
    }

    #[test]
    fn a_placed_designators_corner_comes_back_by_its_own_length() {
        // #1815: a board part's designator is measured on the string it
        // shows, not on `REF**`, so its box's corner is where Altium put
        // it whatever its length, top and bottom (within the 10 nm the
        // check above allows: Altium's unit is 2.54 nm, and the size rounds).
        use crate::altium::pcblib::{Mechanical, Prim, Raw, placed_fields};
        let (h, stroke) = (393_700i32, 1_000i32);
        let size = (f64::from(h - stroke) * 127.0 / 50.0).round() as i64;
        let (c, th) = ([400_000.0, 200_000.0], 90.0f64);
        let want = [1_016_000, 508_000];
        for name in ["R1", "BAT1", "CONN123"] {
            let l = crate::board::text::drawn_width(name, size) as f64 * 50.0 / 127.0;
            for f in [
                Frame {
                    at: [1_000_000, 2_000_000],
                    rot: 0.0,
                    bottom: false,
                },
                Frame {
                    at: [5_000_000, 2_000_000],
                    rot: 90.0,
                    bottom: true,
                },
            ] {
                let tb = if f.bottom { f.rot - th } else { th + f.rot };
                let cb = place(&f, c);
                let (s, co) = (
                    ryu_math::sin(tb.to_radians()),
                    ryu_math::cos(tb.to_radians()),
                );
                let v = [
                    if f.bottom { l / 2.0 } else { -l / 2.0 },
                    -f64::from(h) / 2.0,
                ];
                let corner = [
                    (f64::from(cb[0]) + v[0] * co - v[1] * s).round() as i32,
                    (f64::from(cb[1]) + v[0] * s + v[1] * co).round() as i32,
                ];
                let p = Prim::Text {
                    layer: if f.bottom { 34 } else { 33 },
                    at: corner,
                    height: h,
                    rotation: tb.rem_euclid(360.0),
                    stroke,
                    wide: -1,
                    text: ".Designator".into(),
                    mirrored: f.bottom,
                    comment: false,
                    designator: true,
                    flipped: false,
                    font: 0,
                };
                let raw = Raw {
                    name: "X".into(),
                    params: Props::default(),
                    wide: Vec::new(),
                    prims: vec![local_prim(&p, &f, &BTreeMap::new(), &BTreeMap::new())],
                };
                let got = placed_fields(&raw, &Mechanical::default(), name, "")
                    .reference
                    .unwrap_or_else(|| panic!("{name} {f:?}"));
                assert_eq!(got.rotation_mdeg, 90_000, "{name} {f:?}");
                assert!(
                    (got.at[0] - want[0]).abs() <= 10 && (got.at[1] - want[1]).abs() <= 10,
                    "{name} {f:?}: {:?}, not {want:?}",
                    got.at
                );
            }
        }
    }

    #[test]
    fn layers_are_named_as_altium_names_them() {
        assert_eq!(layer_named("TOP"), Some(1));
        assert_eq!(layer_named("MID4"), Some(5));
        assert_eq!(layer_named("BOTTOM"), Some(32));
        assert_eq!(layer_named("PLANE2"), Some(40));
        assert_eq!(layer_named("TOPSOLDER"), None);
    }

    #[test]
    fn planes_pour_their_nets_over_the_whole_board() {
        use crate::import::model::NetRef;
        let p = props(&[
            ("LAYER1NEXT", "39"),
            ("LAYER39NEXT", "32"),
            ("PLANE1NETNAME", "GND"),
            ("LAYER1DIELHEIGHT", "5mil"),
            ("LAYER39DIELHEIGHT", "5mil"),
        ]);
        let layers = layers(&p, "b", &mut Vec::new(), &mut Rounding::default()).unwrap();
        let doc = PcbDoc {
            board: p,
            nets: vec![props(&[("NAME", "GND")]), props(&[("NAME", "VCC")])],
            polygons: vec![props(&[
                ("LAYER", "PLANE1"),
                ("NET", "1"),
                ("POLYGONTYPE", "Split Plane"),
                ("KIND0", "0"),
                ("VX0", "0mil"),
                ("VY0", "0mil"),
                ("KIND1", "0"),
                ("VX1", "100mil"),
                ("VY1", "0mil"),
                ("KIND2", "0"),
                ("VX2", "100mil"),
                ("VY2", "100mil"),
            ])],
            ..PcbDoc::default()
        };
        let refs: BTreeMap<u16, NetRef> = [
            (0, NetRef::Rail("GND".into())),
            (1, NetRef::Rail("VCC".into())),
        ]
        .into();
        let mut b = empty_board();
        pours(
            &doc,
            &layers,
            &refs,
            &mut b,
            "b",
            &mut Vec::new(),
            &mut Rounding::default(),
        );
        let plane = &b.pours[&Key::new("pour", "plane:1")];
        assert!(plane.1.whole);
        assert_eq!(plane.1.layer, CopperLayer::Inner(1));
        assert_eq!(plane.0, NetRef::Rail("GND".into()));
        let split = b.pours.values().find(|p| !p.1.whole).unwrap();
        assert_eq!(split.0, NetRef::Rail("VCC".into()));
        assert!(split.1.priority > plane.1.priority);
    }

    #[test]
    fn free_copper_pours_and_keepouts_keep_out() {
        use crate::altium::pcblib::{Prefix, Prim};
        use crate::footprint::Keep;
        use crate::import::model::NetRef;
        let pre = |layer: u8, net: Option<u16>, flags: u16| Prefix {
            layer,
            flags,
            net,
            polygon: None,
            component: None,
        };
        let sq = |x: i32| -> Vec<[f64; 2]> {
            vec![
                [0.0, 0.0],
                [f64::from(x), 0.0],
                [f64::from(x), f64::from(x)],
                [0.0, f64::from(x)],
            ]
        };
        let t = |a: [i32; 2], b: [i32; 2]| Prim::Track {
            layer: 56,
            a,
            b,
            width: 100,
        };
        let doc = PcbDoc {
            nets: vec![props(&[("NAME", "GND")])],
            prims: vec![
                (
                    "Fills6",
                    0,
                    pre(1, Some(0), 0x0C),
                    Prim::Fill {
                        layer: 1,
                        a: [0, 0],
                        b: [100_000, 50_000],
                        rotation: 0.0,
                    },
                ),
                (
                    "Fills6",
                    1,
                    pre(1, None, 0x0C),
                    Prim::Fill {
                        layer: 1,
                        a: [0, 0],
                        b: [100_000, 50_000],
                        rotation: 0.0,
                    },
                ),
                (
                    "Regions6",
                    0,
                    pre(32, None, 0x20C),
                    Prim::Region {
                        layer: 32,
                        params: props(&[("KIND", "0")]),
                        outline: sq(100_000),
                        holes: 0,
                    },
                ),
                (
                    "Regions6",
                    1,
                    pre(1, None, 0x0C),
                    Prim::Region {
                        layer: 1,
                        params: props(&[("KIND", "1")]),
                        outline: sq(50_000),
                        holes: 0,
                    },
                ),
                ("Tracks6", 0, pre(56, None, 0x0C), t([0, 0], [100_000, 0])),
                (
                    "Tracks6",
                    1,
                    pre(56, None, 0x0C),
                    t([100_000, 100_000], [100_000, 0]),
                ),
                (
                    "Tracks6",
                    2,
                    pre(56, None, 0x0C),
                    t([100_000, 100_000], [0, 100_000]),
                ),
                ("Tracks6", 3, pre(56, None, 0x0C), t([0, 100_000], [0, 0])),
                (
                    "Tracks6",
                    4,
                    pre(33, None, 0x0C),
                    Prim::Track {
                        layer: 33,
                        a: [0, 0],
                        b: [1, 0],
                        width: 100,
                    },
                ),
            ],
            ..PcbDoc::default()
        };
        let layers = Layers {
            copper: [(1, CopperLayer::Top), (32, CopperLayer::Bottom)].into(),
            ..Layers::default()
        };
        let refs: BTreeMap<u16, NetRef> = [(0, NetRef::Rail("GND".into()))].into();
        let mut b = empty_board();
        let mut notes = Vec::new();
        shapes(
            &doc,
            &layers,
            &refs,
            &BTreeMap::new(),
            &mut b,
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert_eq!(b.pours.len(), 1);
        assert_eq!(
            b.pours
                .values()
                .next()
                .unwrap()
                .1
                .contour
                .as_ref()
                .unwrap()
                .edges
                .len(),
            4
        );
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.code == Code::ImportShapeAsPour)
        );
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "free_copper")
        );
        let kos: Vec<(&Vec<String>, &Vec<Keep>)> =
            b.keepouts.values().map(|k| (&k.layers, &k.keeps)).collect();
        assert!(
            kos.contains(&(&vec!["bottom".to_owned()], &vec![Keep::Copper])),
            "{kos:?}"
        );
        assert!(
            kos.contains(&(&vec!["top".to_owned()], &vec![Keep::Pours])),
            "{kos:?}"
        );
        assert!(
            kos.contains(&(&vec!["all".to_owned()], &vec![Keep::Copper])),
            "{kos:?}"
        );
        assert_eq!(b.keepouts.len(), 3);
        assert_eq!(b.drawings.len(), 1);
        assert_eq!(b.drawings.values().next().unwrap().layer, "silk.top");
    }

    /// ryueda 25.B (#2052): a uniform through via of no net is a plated
    /// hole under its own tenting (bit 0x20 the top, 0x40 the bottom: as
    /// limesdr-usb's and gbpp's own mask Gerbers show); one no wider than
    /// its drill is plated with no ring; a blind one and one of several
    /// diameters are left out and said.
    #[test]
    fn a_through_via_of_no_net_is_a_hole() {
        use crate::altium::pcblib::{Prefix, Prim, ViaStack};
        let p = props(&[
            ("LAYER1NEXT", "39"),
            ("LAYER39NEXT", "32"),
            ("PLANE1NETNAME", "GND"),
            ("LAYER1DIELHEIGHT", "5mil"),
            ("LAYER39DIELHEIGHT", "5mil"),
        ]);
        let layers = layers(&p, "b", &mut Vec::new(), &mut Rounding::default()).unwrap();
        // Altium's 1e-4 mil: 50 mil wide, 28 mil drilled.
        let via = |x: i32, flags: u16, diameter: i32, span: [u8; 2], stack: ViaStack| {
            let prefix = Prefix {
                layer: 74,
                flags,
                ..Prefix::default()
            };
            let via = Prim::Via {
                c: [x * 1_000_000, 0],
                diameter,
                hole: 280_000,
                span,
                stack,
            };
            ("Vias6", x as usize, prefix, via)
        };
        let two = ViaStack {
            mode: 1,
            diameters: std::array::from_fn(|k| if k == 0 { 600_000 } else { 500_000 }),
            ..Default::default()
        };
        let plain = ViaStack::default;
        let doc = PcbDoc {
            board: p,
            prims: vec![
                via(1, 0x0c, 500_000, [1, 32], plain()),
                via(2, 0x6c, 500_000, [1, 32], plain()),
                via(3, 0x2c, 500_000, [1, 32], plain()),
                via(4, 0x0c, 280_000, [1, 32], plain()),
                via(5, 0x6c, 500_000, [1, 39], plain()),
                via(6, 0x6c, 500_000, [1, 32], two),
                via(7, 0x6c, 500_000, [1, 32], plain()),
                via(7, 0x6c, 500_000, [1, 32], plain()),
            ],
            ..PcbDoc::default()
        };
        let (mut b, mut notes) = (empty_board(), Vec::new());
        free_copper(
            &doc,
            &layers,
            &BTreeMap::new(),
            &mut b,
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert!(b.vias.is_empty());
        let mut holes: Vec<_> = b
            .holes
            .values()
            .map(|(net, h)| {
                assert!(net.is_none());
                (h.at[0], h.drill_nm, h.pad_nm, h.plated, h.tented)
            })
            .collect();
        holes.sort_unstable();
        let ring = Some(1_270_000);
        assert_eq!(
            holes,
            [
                (2_540_000, 711_200, ring, true, false),
                (5_080_000, 711_200, ring, true, true),
                (7_620_000, 711_200, ring, true, true),
                (10_160_000, 711_200, None, true, false),
                (17_780_000, 711_200, ring, true, true),
            ]
        );
        let said: Vec<_> = notes
            .iter()
            .map(|n| {
                let d = &n.0.error.details;
                (
                    n.0.error.code,
                    d["reason"].clone(),
                    d["fields"].clone(),
                    d["count"].clone(),
                )
            })
            .collect();
        use serde_json::{Value::Null, json};
        assert_eq!(
            said,
            [
                (Code::ImportDropped, json!("duplicate"), Null, json!(1)),
                (Code::ImportDropped, json!("no_net"), Null, json!(2)),
                (Code::ImportIgnored, Null, json!(["via.mask"]), json!(1)),
                (Code::ImportIgnored, Null, json!(["via.tenting"]), json!(1)),
            ]
        );
    }

    /// A string's outline is the source's only in Altium's own strokes,
    /// and only where its characters are what is drawn (ryueda 27.C).
    #[test]
    fn a_string_in_another_font_or_of_a_value_is_drawn_otherwise() {
        let of = |text: &str, font: u8| {
            drawn_here(
                font,
                &crate::footprint::Shape::Text {
                    text: text.into(),
                    at: [0, 0],
                    rotation_mdeg: 0,
                    size_nm: [1, 1],
                    thickness_nm: 1,
                    hidden: false,
                    mirrored: None,
                    justify: None,
                    outline: None,
                },
            )
        };
        assert_eq!(of("Titan", 0), None);
        assert_eq!(of("Titan", 1), Some("truetype"));
        assert_eq!(of("Titan", 2), Some("barcode"));
        assert_eq!(of(".PCBNumberMiromico", 0), Some("special_string"));
        assert_eq!(of(".Layer_Name", 0), Some("special_string"));
        assert_eq!(of(".5 mm", 0), None);
        assert_eq!(of("...", 0), None);
        assert_eq!(of("v.Next", 0), None);
    }

    /// #2175: copper of no net is a copper drawing: texts placed and
    /// mirrored as silk's are, tracks lines, arcs arcs, circles or, too
    /// short to bend, lines. What is on a plane, on a layer the stack
    /// lacks or on every layer stays out, and what is on a net or kept
    /// out is no drawing.
    #[test]
    fn copper_of_no_net_is_drawn() {
        use crate::altium::pcblib::{Prefix, Prim};
        use crate::footprint::Shape;
        let text = |layer: u8, mirrored: bool| Prim::Text {
            layer,
            at: [100_000, 100_000],
            height: 600_000,
            rotation: 90.0,
            stroke: 100_000,
            wide: -1,
            text: "REV A".into(),
            mirrored,
            comment: false,
            designator: false,
            flipped: false,
            font: 0,
        };
        let track = |layer: u8, x: i32| Prim::Track {
            layer,
            a: [0, 0],
            b: [x, 0],
            width: 10_000,
        };
        let arc = |start: f64, end: f64, radius: i32| Prim::Arc {
            layer: 1,
            c: [0, 0],
            radius,
            start,
            end,
            width: 10_000,
        };
        let layers = Layers {
            copper: [
                (1, CopperLayer::Top),
                (39, CopperLayer::Inner(1)),
                (32, CopperLayer::Bottom),
            ]
            .into(),
            planes: [(39, (Some("GND".into()), 0))].into(),
            ..Layers::default()
        };
        let drawn = |prims: Vec<(Option<u16>, u16, Prim)>| {
            let prims = prims.into_iter().enumerate().map(|(i, (net, flags, p))| {
                let prefix = Prefix {
                    flags,
                    net,
                    ..Prefix::default()
                };
                ("Prims", i, prefix, p)
            });
            let doc = PcbDoc {
                prims: prims.collect(),
                ..PcbDoc::default()
            };
            let (mut b, mut notes) = (empty_board(), Vec::new());
            shapes(
                &doc,
                &layers,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &mut b,
                "b",
                &mut notes,
                &mut Rounding::default(),
            );
            let said: Vec<(String, u64)> = notes
                .iter()
                .map(|n| {
                    let d = &n.0.error.details;
                    assert_eq!(d["item"], "copper drawings");
                    (
                        d["reason"].as_str().unwrap().to_owned(),
                        d["count"].as_u64().unwrap(),
                    )
                })
                .collect();
            (b.drawings.into_values().collect::<Vec<_>>(), said)
        };
        // Texts where silk's land.
        for (copper, silk, mirrored) in [(1, 33, false), (1, 33, true), (32, 34, true)] {
            let (c, said) = drawn(vec![(None, 0x0C, text(copper, mirrored))]);
            let (s, _) = drawn(vec![(None, 0x0C, text(silk, mirrored))]);
            assert_eq!((c.len(), s.len()), (1, 1));
            assert_eq!(c[0].shape, s[0].shape);
            assert_eq!(c[0].layer.replace("copper", "silk"), s[0].layer);
            assert!(said.is_empty(), "{said:?}");
        }
        let one = |p: Prim| {
            let (d, said) = drawn(vec![(None, 0x0C, p)]);
            assert_eq!((d.len(), said.len()), (1, 0));
            assert_eq!(d[0].layer, "copper.top");
            d[0].shape.clone()
        };
        assert!(matches!(one(track(1, 100_000)), Shape::Line { .. }));
        assert!(matches!(one(arc(0.0, 90.0, 100_000)), Shape::Arc { .. }));
        assert!(matches!(
            one(arc(0.0, 360.0, 100_000)),
            Shape::Circle { .. }
        ));
        assert!(matches!(one(arc(0.0, 0.01, 1_000)), Shape::Line { .. }));
        let (d, said) = drawn(vec![
            (None, 0x0C, text(39, false)),
            (None, 0x0C, track(39, 100_000)),
            (None, 0x0C, text(5, false)),
            (None, 0x0C, text(74, false)),
            (Some(0), 0x0C, track(1, 100_000)),
            (None, 0x20C, arc(0.0, 90.0, 100_000)),
        ]);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            said,
            [
                ("layer".to_owned(), 1),
                ("multi_layer".to_owned(), 1),
                ("plane".to_owned(), 2)
            ]
        );
    }

    /// #1814: board text keeps its own mirror. An unmirrored string on
    /// the bottom overlay says `mirrored: false` and is stored at its own
    /// turn; a mirrored one there says nothing (its layer's way) and is
    /// stored turned the other way; a mirrored one on the top says `true`.
    /// Each keeps the centre its corner gives (`from_corner`).
    #[test]
    fn board_text_keeps_its_own_mirror() {
        use crate::altium::pcblib::{Prefix, Prim};
        use crate::footprint::Shape;
        let pre = |layer: u8| Prefix {
            layer,
            flags: 0x0C,
            net: None,
            polygon: None,
            component: None,
        };
        let text = |layer: u8, x: i32, s: &str, mirrored: bool| Prim::Text {
            layer,
            at: [x, 100_000],
            height: 600_000,
            rotation: 90.0,
            stroke: 100_000,
            wide: -1,
            text: s.into(),
            mirrored,
            comment: false,
            designator: false,
            flipped: false,
            font: 0,
        };
        let doc = PcbDoc {
            prims: vec![
                ("Texts6", 0, pre(34), text(34, 100_000, "P", false)),
                ("Texts6", 1, pre(34), text(34, 2_000_000, "M", true)),
                ("Texts6", 2, pre(33), text(33, 4_000_000, "T", true)),
            ],
            ..PcbDoc::default()
        };
        let mut b = empty_board();
        shapes(
            &doc,
            &Layers::default(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &mut b,
            "b",
            &mut Vec::new(),
            &mut Rounding::default(),
        );
        let r = &mut Rounding::default();
        let (h, stroke) = (units::nm(600_000, r), units::nm(100_000, r));
        let size = [(h - stroke).max(stroke), h];
        for (s, x, layer, mirrored, flag, rot) in [
            ("P", 100_000, "silk.bottom", false, Some(false), 90_000),
            ("M", 2_000_000, "silk.bottom", true, None, 270_000),
            ("T", 4_000_000, "silk.top", true, Some(true), 270_000),
        ] {
            let g = b
                .drawings
                .values()
                .find(|g| matches!(&g.shape, Shape::Text { text, .. } if text == s))
                .unwrap_or_else(|| panic!("{s}: {:?}", b.drawings));
            assert_eq!(g.layer, layer, "{s}");
            let corner = [units::nm(i64::from(x), r), units::nm(100_000, r)];
            let Shape::Text {
                at,
                rotation_mdeg,
                mirrored: m,
                ..
            } = &g.shape
            else {
                unreachable!()
            };
            assert_eq!((*m, *rotation_mdeg), (flag, rot), "{s}");
            assert_eq!(
                *at,
                crate::board::text::from_corner(s, corner, 90_000, size, mirrored),
                "{s}"
            );
        }
    }

    /// #2330: a special string draws the project's parameter, whatever
    /// its case, on copper and silk alike, at the string's own corner; one
    /// no parameter gives is drawn as its name and said; an empty value
    /// draws nothing.
    #[test]
    fn a_special_string_reads_the_projects_parameter() {
        use super::super::pcblib::{Prefix, Prim};
        use crate::footprint::Shape;
        let pre = |layer| Prefix {
            layer,
            flags: 0,
            net: None,
            polygon: None,
            component: None,
        };
        let text = |layer, x, t: &str| Prim::Text {
            layer,
            at: [x, 100_000],
            height: 600_000,
            rotation: 0.0,
            stroke: 100_000,
            text: t.into(),
            wide: -1,
            mirrored: false,
            comment: false,
            designator: false,
            flipped: false,
            font: 0,
        };
        let doc = PcbDoc {
            prims: vec![
                ("Texts6", 0, pre(1), text(1, 100_000, ".PCBNumberMiromico")),
                (
                    "Texts6",
                    1,
                    pre(33),
                    text(33, 200_000, ".pcbnumbermiromico"),
                ),
                ("Texts6", 2, pre(33), text(33, 300_000, ".Print_Date")),
                ("Texts6", 3, pre(33), text(33, 400_000, ".Blank")),
                ("Texts6", 4, pre(33), text(33, 500_000, "Rev")),
            ],
            parameters: [
                ("pcbnumbermiromico", "P3137001-02"),
                ("blank", ""),
                ("rev", "B"),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into(),
            ..PcbDoc::default()
        };
        let mut b = empty_board();
        let mut notes = Vec::new();
        let mut layers = Layers::default();
        layers
            .copper
            .insert(1, crate::board::file::CopperLayer::Top);
        shapes(
            &doc,
            &layers,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &mut b,
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        let mut drawn: Vec<(String, String)> = b
            .drawings
            .values()
            .map(|g| match &g.shape {
                Shape::Text { text, .. } => (g.layer.clone(), text.clone()),
                s => panic!("{s:?}"),
            })
            .collect();
        drawn.sort();
        let want = |l: &str, t: &str| (l.to_owned(), t.to_owned());
        assert_eq!(
            drawn,
            [
                want("copper.top", "P3137001-02"),
                want("silk.top", ".Print_Date"),
                want("silk.top", "P3137001-02"),
                want("silk.top", "Rev"),
            ]
        );
        // The value in Altium's own strokes is the source's outline.
        assert!(b.approximate.is_empty(), "{:?}", b.approximate);
        // Placed by the value's own length, and found again by the name.
        let key = Key::new("drawing", "text:1:100000,100000:.PCBNumberMiromico");
        let Shape::Text { at, .. } = &b.drawings[&key].shape else {
            unreachable!()
        };
        let r = &mut Rounding::default();
        let (h, stroke) = (units::nm(600_000, r), units::nm(100_000, r));
        let corner = [units::nm(100_000, r); 2];
        assert_eq!(
            *at,
            crate::board::text::from_corner(
                "P3137001-02",
                corner,
                0,
                [(h - stroke).max(stroke), h],
                false
            )
        );
        let said: Vec<_> = notes
            .iter()
            .filter(|n| n.0.error.details["reason"] == "special_string")
            .collect();
        assert_eq!(said.len(), 1, "{notes:?}");
        assert_eq!(
            said[0].0.error.details["fields"],
            serde_json::json!([".Print_Date"])
        );
        // Copper that comes of a value is named: what it reads and where.
        let copper: Vec<_> = notes
            .iter()
            .filter(|n| n.0.error.details["reason"] == "special_string_value")
            .collect();
        assert_eq!(copper.len(), 1, "{notes:?}");
        assert_eq!(copper[0].0.error.details["count"], 1);
        assert_eq!(
            copper[0].0.error.details["texts"],
            serde_json::json!([{"text": "P3137001-02", "layer": "copper.top",
                "name": ".PCBNumberMiromico"}])
        );
        assert!(
            copper[0]
                .0
                .error
                .message
                .contains("\"P3137001-02\" on copper.top"),
            "{}",
            copper[0].0.error.message
        );
    }

    /// #2330: a special string that draws nothing (on every layer, on a
    /// plane, on copper the stack lacks) is said to be left out, and never
    /// that it, or its name, is on the board.
    #[test]
    fn a_special_string_left_out_is_never_said_to_be_drawn() {
        use super::super::pcblib::{Prefix, Prim};
        let text = |i: usize, layer, t: &str| {
            let pre = Prefix {
                layer,
                flags: 0,
                net: None,
                polygon: None,
                component: None,
            };
            let text = Prim::Text {
                layer,
                at: [100_000 * i as i32, 100_000],
                height: 600_000,
                rotation: 0.0,
                stroke: 100_000,
                text: t.into(),
                wide: -1,
                mirrored: false,
                comment: false,
                designator: false,
                flipped: false,
                font: 0,
            };
            ("Texts6", i, pre, text)
        };
        let on = [74, 39, 5];
        let prims = on.iter().enumerate().flat_map(|(i, l)| {
            let i = 2 * i;
            [text(i, *l, ".Rev"), text(i + 1, *l, ".Nope")]
        });
        let doc = PcbDoc {
            prims: prims.collect(),
            parameters: [("rev".to_owned(), "B".to_owned())].into(),
            ..PcbDoc::default()
        };
        let mut layers = Layers::default();
        let top = crate::board::file::CopperLayer::Top;
        layers.copper.insert(1, top);
        layers.planes.insert(39, Default::default());
        let mut b = empty_board();
        let mut notes = Vec::new();
        shapes(
            &doc,
            &layers,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &mut b,
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert!(b.drawings.is_empty(), "{:?}", b.drawings);
        assert!(b.approximate.is_empty(), "{:?}", b.approximate);
        let mut said: Vec<(String, u64)> = notes
            .iter()
            .map(|n| {
                let d = &n.0.error.details;
                let why = d["reason"].as_str().unwrap().to_owned();
                (why, d["count"].as_u64().unwrap())
            })
            .collect();
        said.sort();
        let want = ["layer", "multi_layer", "plane"].map(|w| (w.to_owned(), 2));
        assert_eq!(said, want, "{notes:?}");
    }

    fn empty_board() -> crate::import::model::Board {
        crate::import::model::Board {
            name: "b".into(),
            outline: crate::board::file::Contour {
                start: [0, 0],
                edges: Vec::new(),
            },
            cutouts: Vec::new(),
            stackup: None,
            preset: crate::board::preset::base_for(2),
            rules: Default::default(),
            class_rules: BTreeMap::new(),
            scoped: BTreeMap::new(),
            severity: BTreeMap::new(),
            checks_off: Vec::new(),
            part_classes: BTreeMap::new(),
            match_groups: BTreeMap::new(),
            rooms: BTreeMap::new(),
            placements: BTreeMap::new(),
            tracks: BTreeMap::new(),
            vias: BTreeMap::new(),
            holes: BTreeMap::new(),
            pours: BTreeMap::new(),
            keepouts: BTreeMap::new(),
            drawings: BTreeMap::new(),
            in_pours: BTreeMap::new(),
            approximate: BTreeMap::new(),
            in_file: Default::default(),
            via_in_pad_from: None,
        }
    }

    #[test]
    fn a_chain_that_loops_or_disagrees_is_refused() {
        let p = props(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "1")]);
        let e = layers(&p, "b", &mut Vec::new(), &mut Rounding::default()).unwrap_err();
        assert_eq!(e.details["reason"], "stack");
    }
}
