//! The 3D board (ryueda 19.F, design 1361) without a window: what
//! `board.model3d` answers, built into what the 3D tile draws.
//!
//! Positions are f32 metres relative to the centre of the board's box,
//! the top face at z = 0 and the bottom at minus the thickness, as the
//! answer's heights are. The bare board is its outline's, cutouts' and
//! holes' walls (arcs flattened here), a quad over the box for each face
//! (textured by the Board pass, transparent outside the outline), and
//! the stackup's bands along the edge. A part is its models' instances,
//! each a mesh key and a matrix, or a placeholder: its courtyard raised
//! to its height, drawn translucent.

use serde_json::Value;
use std::collections::BTreeMap;

/// A point in metres.
pub type V3 = [f32; 3];

/// The bare board's substrate, its walls' colour.
pub const SUBSTRATE: [u8; 3] = [150, 140, 95];
/// Copper: plated holes' walls and copper's band at the edge.
pub const COPPER: [u8; 3] = [184, 115, 51];
/// A core's band at the edge.
pub const CORE: [u8; 3] = [160, 150, 100];
/// A prepreg's band at the edge.
pub const PREPREG: [u8; 3] = [135, 128, 82];

/// How far the stackup's bands stand out of the edge's walls, so they
/// never fight them for depth: 2 µm.
pub const BAND_LIFT: f32 = 2e-6;

/// Segments in a whole circle: an arc gets its share, a hole all of them.
pub const CIRCLE: usize = 32;

/// A flat quad: its corners in order round it, its normal and colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Quad {
    pub corners: [V3; 4],
    pub normal: V3,
    pub colour: [u8; 3],
}

/// What a wall belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wall {
    Outline,
    Cutout,
    /// A hole's, plated or not.
    Hole {
        plated: bool,
    },
}

/// A face of the board: a quad over the board's box at its height, with
/// UVs into that side's texture (rows top first; the bottom's texture is
/// drawn mirrored, as the Board tile shows the bottom).
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub corners: [V3; 4],
    pub uv: [[f32; 2]; 4],
    pub normal: V3,
}

/// One of a part's models: the mesh it draws and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub key: String,
    /// Column-major, as wgpu takes it: the mesh's metres to the scene's.
    pub matrix: [[f32; 4]; 4],
}

/// A part no model draws: its courtyard raised to its height.
#[derive(Clone, Debug, PartialEq)]
pub struct Placeholder {
    pub reason: String,
    /// A mesh's error, when meshing failed.
    pub error: Option<Value>,
    /// The courtyard, in the scene's metres.
    pub ring: Vec<[f32; 2]>,
    /// From the board's face out: `[low, high]`.
    pub z: [f32; 2],
}

impl Placeholder {
    /// Its walls and caps as triangles, the caps fanned from the first
    /// corner (a courtyard's frame is convex).
    pub fn triangles(&self) -> Vec<[V3; 3]> {
        let [lo, hi] = self.z;
        let n = self.ring.len();
        let mut out = Vec::with_capacity(4 * n);
        for i in 0..n {
            let [ax, ay] = self.ring[i];
            let [bx, by] = self.ring[(i + 1) % n];
            out.push([[ax, ay, lo], [bx, by, lo], [bx, by, hi]]);
            out.push([[ax, ay, lo], [bx, by, hi], [ax, ay, hi]]);
        }
        for i in 1..n.saturating_sub(1) {
            let (a, b, c) = (self.ring[0], self.ring[i], self.ring[i + 1]);
            out.push([[a[0], a[1], hi], [b[0], b[1], hi], [c[0], c[1], hi]]);
            out.push([[a[0], a[1], lo], [c[0], c[1], lo], [b[0], b[1], lo]]);
        }
        out
    }
}

impl Placeholder {
    /// Its prism's edges: the courtyard at both heights and the walls'
    /// corners between them.
    pub fn edges(&self) -> Vec<[V3; 2]> {
        let [lo, hi] = self.z;
        let n = self.ring.len();
        let mut out = Vec::with_capacity(3 * n);
        for i in 0..n {
            let [ax, ay] = self.ring[i];
            let [bx, by] = self.ring[(i + 1) % n];
            out.push([[ax, ay, lo], [bx, by, lo]]);
            out.push([[ax, ay, hi], [bx, by, hi]]);
            out.push([[ax, ay, lo], [ax, ay, hi]]);
        }
        out
    }
}

/// The twelve edges of the box `lo`..`hi` carried by `m` (column-major).
pub fn box_edges(lo: V3, hi: V3, m: &[[f32; 4]; 4]) -> Vec<[V3; 2]> {
    let corner = |i: usize| {
        let c = [0, 1, 2].map(|k| if i >> k & 1 == 1 { hi[k] } else { lo[k] });
        [0, 1, 2].map(|r| (0..3).map(|k| m[k][r] * c[k]).sum::<f32>() + m[3][r])
    };
    let mut out = Vec::with_capacity(12);
    for i in 0..8 {
        for k in 0..3 {
            if i >> k & 1 == 0 {
                out.push([corner(i), corner(i | 1 << k)]);
            }
        }
    }
    out
}

/// A placed part as the 3D tile holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Part3d {
    /// `<board>:<designator>`, the reference the window selects.
    pub reference: String,
    pub designator: String,
    pub bottom: bool,
    pub dnp: bool,
    pub models: Vec<Instance>,
    pub placeholder: Option<Placeholder>,
}

impl Part3d {
    /// What the selection outline draws round it (ryueda 19.F): each
    /// held model's box and its placeholder's prism.
    pub fn outline<'m>(&self, mesh: impl Fn(&str) -> Option<&'m MeshGeom>) -> Vec<[V3; 2]> {
        let mut out = Vec::new();
        for i in &self.models {
            if let Some(g) = mesh(&i.key) {
                out.extend(box_edges(g.lo, g.hi, &i.matrix));
            }
        }
        if let Some(h) = &self.placeholder {
            out.extend(h.edges());
        }
        out
    }
}

/// The board in 3D.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Board3d {
    /// `board/<id>`, as the answer names it.
    pub board: String,
    pub token: Option<String>,
    /// The scene's origin on the board, nm.
    pub centre_nm: [i64; 2],
    /// The board's box, nm: what the faces' textures cover.
    pub bbox_nm: [i64; 4],
    pub thickness: f32,
    pub walls: Vec<(Wall, Quad)>,
    pub bands: Vec<Quad>,
    /// The faces' boundary in the scene's metres: the outline counter-
    /// clockwise, then the cutouts and holes clockwise, so a point's
    /// winding is nonzero exactly on the board (the Board pass's rule).
    pub rings: Vec<Vec<[f32; 2]>>,
    pub top: Option<Face>,
    pub bottom: Option<Face>,
    pub parts: Vec<Part3d>,
    /// Each mesh's key and its state's word (`cached`, `pending`,
    /// `failed`, `no_mesher`, `mesher_too_old`).
    pub meshes: Vec<(String, String)>,
    /// Why the ryucad found can mesh nothing: it is too old (#2153).
    pub mesher_error: Option<String>,
    pub finish: Option<String>,
    pub mask_colour: Option<String>,
    pub silk_colour: Option<String>,
}

impl Board3d {
    /// The board `board.model3d` answered whole.
    pub fn build(v: &Value) -> Result<Board3d, String> {
        let outline = contour(&v["outline"]).ok_or("an answer without its outline")?;
        let cutouts: Vec<Vec<[i64; 2]>> = v["cutouts"]
            .as_array()
            .map(|a| a.iter().filter_map(contour).collect())
            .unwrap_or_default();
        let bbox_nm = bounds(&outline);
        let centre_nm = [
            bbox_nm[0] / 2 + bbox_nm[2] / 2,
            bbox_nm[1] / 2 + bbox_nm[3] / 2,
        ];
        let thickness = v["thickness_nm"]
            .as_i64()
            .ok_or("an answer without thickness_nm")? as f32
            * 1e-9;
        let at = |p: [i64; 2]| -> [f32; 2] {
            [
                (p[0] - centre_nm[0]) as f32 * 1e-9,
                (p[1] - centre_nm[1]) as f32 * 1e-9,
            ]
        };
        let mut walls = Vec::new();
        let mut bands = Vec::new();
        let stack = stack_bands(&v["stackup"]);
        let mut edge = |ring: &[[i64; 2]], wall: Wall, out: &mut Vec<(Wall, Quad)>| {
            // Walls face away from the material: out of the outline,
            // into a cutout or a hole.
            let outward = signed_area(ring) > 0.0;
            let away = if wall == Wall::Outline {
                outward
            } else {
                !outward
            };
            let colour = match wall {
                Wall::Hole { plated: true } => COPPER,
                _ => SUBSTRATE,
            };
            for i in 0..ring.len() {
                let a = at(ring[i]);
                let b = at(ring[(i + 1) % ring.len()]);
                if a == b {
                    continue;
                }
                let n = normal(a, b, away);
                out.push((
                    wall,
                    Quad {
                        corners: [
                            [a[0], a[1], 0.0],
                            [b[0], b[1], 0.0],
                            [b[0], b[1], -thickness],
                            [a[0], a[1], -thickness],
                        ],
                        normal: n,
                        colour,
                    },
                ));
                if !matches!(wall, Wall::Hole { .. }) {
                    let lift = |p: [f32; 2]| [p[0] + n[0] * BAND_LIFT, p[1] + n[1] * BAND_LIFT];
                    let (la, lb) = (lift(a), lift(b));
                    for &(top, bottom, colour) in &stack {
                        bands.push(Quad {
                            corners: [
                                [la[0], la[1], top],
                                [lb[0], lb[1], top],
                                [lb[0], lb[1], bottom],
                                [la[0], la[1], bottom],
                            ],
                            normal: n,
                            colour,
                        });
                    }
                }
            }
        };
        let mut rings = Vec::new();
        let mut ring_of = |r: &[[i64; 2]], ccw: bool| {
            let mut out: Vec<[f32; 2]> = r.iter().map(|p| at(*p)).collect();
            if (signed_area(r) > 0.0) != ccw {
                out.reverse();
            }
            rings.push(out);
        };
        edge(&outline, Wall::Outline, &mut walls);
        ring_of(&outline, true);
        for c in &cutouts {
            edge(c, Wall::Cutout, &mut walls);
            ring_of(c, false);
        }
        for h in v["holes"].as_array().into_iter().flatten() {
            let ring = hole_ring(h).ok_or_else(|| format!("a hole that isn't one: {h}"))?;
            let plated = h["plated"].as_bool().unwrap_or(false);
            edge(&ring, Wall::Hole { plated }, &mut walls);
            ring_of(&ring, false);
        }
        let [x0, y0] = at([bbox_nm[0], bbox_nm[1]]);
        let [x1, y1] = at([bbox_nm[2], bbox_nm[3]]);
        let top = Face {
            corners: [[x0, y0, 0.0], [x1, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0]],
            uv: [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            normal: [0.0, 0.0, 1.0],
        };
        let z = -thickness;
        let bottom = Face {
            corners: [[x0, y0, z], [x0, y1, z], [x1, y1, z], [x1, y0, z]],
            uv: [[1.0, 1.0], [1.0, 0.0], [0.0, 0.0], [0.0, 1.0]],
            normal: [0.0, 0.0, -1.0],
        };
        let shift = [centre_nm[0] as f64 * 1e-9, centre_nm[1] as f64 * 1e-9];
        let mut parts = Vec::new();
        for p in v["parts"].as_array().into_iter().flatten() {
            parts.push(part(p, &at, shift, thickness)?);
        }
        let text = |k: &str| v[k].as_str().map(str::to_owned);
        Ok(Board3d {
            board: text("board").unwrap_or_default(),
            token: text("token"),
            centre_nm,
            bbox_nm,
            thickness,
            walls,
            bands,
            rings,
            top: Some(top),
            bottom: Some(bottom),
            parts,
            meshes: meshes(v),
            mesher_error: mesher_error(v),
            finish: text("finish"),
            mask_colour: text("mask_colour"),
            silk_colour: text("silk_colour"),
        })
    }

    /// This board with a `since` answer's mesh states: the board hasn't
    /// moved.
    pub fn with_meshes(&mut self, v: &Value) {
        self.meshes = meshes(v);
        self.mesher_error = mesher_error(v);
    }

    /// The part `reference`.
    pub fn part(&self, reference: &str) -> Option<&Part3d> {
        self.parts.iter().find(|p| p.reference == reference)
    }
}

/// `mesher_error`'s message.
fn mesher_error(v: &Value) -> Option<String> {
    v["mesher_error"]["message"].as_str().map(str::to_owned)
}

/// `meshes[]`: each key and its state.
fn meshes(v: &Value) -> Vec<(String, String)> {
    v["meshes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            Some((
                m["key"].as_str()?.to_owned(),
                m["state"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// The stackup's bands from the top: each layer's top and bottom, in
/// metres, and its colour.
fn stack_bands(v: &Value) -> Vec<(f32, f32, [u8; 3])> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let top = l["z_top_nm"].as_i64()? as f32 * 1e-9;
            let bottom = l["z_bottom_nm"].as_i64()? as f32 * 1e-9;
            let colour = match (l["kind"].as_str()?, l["form"].as_str()) {
                ("copper", _) => COPPER,
                (_, Some("prepreg")) => PREPREG,
                _ => CORE,
            };
            Some((top, bottom, colour))
        })
        .collect()
}

/// One part of the answer, moved to the scene's origin.
fn part(
    p: &Value,
    at: &dyn Fn([i64; 2]) -> [f32; 2],
    shift: [f64; 2],
    thickness: f32,
) -> Result<Part3d, String> {
    let reference = p["ref"].as_str().ok_or("a part without ref")?.to_owned();
    let bottom = p["side"] == "bottom";
    let mut models = Vec::new();
    for m in p["models"].as_array().into_iter().flatten() {
        let key = m["key"]
            .as_str()
            .ok_or_else(|| format!("{reference}: a model without key"))?;
        let r = &m["pose"]["r"];
        let t = &m["pose"]["t"];
        let num = |x: &Value| {
            x.as_f64()
                .ok_or_else(|| format!("{reference}: a pose that isn't numbers"))
        };
        let mut matrix = [[0.0f32; 4]; 4];
        for (col, out) in matrix.iter_mut().take(3).enumerate() {
            for (row, o) in out.iter_mut().take(3).enumerate() {
                *o = num(&r[row][col])? as f32;
            }
        }
        matrix[3] = [
            (num(&t[0])? - shift[0]) as f32,
            (num(&t[1])? - shift[1]) as f32,
            num(&t[2])? as f32,
            1.0,
        ];
        models.push(Instance {
            key: key.to_owned(),
            matrix,
        });
    }
    let placeholder = match p.get("placeholder") {
        None => None,
        Some(h) => {
            let mut ring: Vec<[f32; 2]> = h["outline"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|q| Some(at([q[0].as_i64()?, q[1].as_i64()?])))
                .collect();
            if ring.len() < 3 {
                // No courtyard: a millimetre square where the part is.
                let c = [
                    p["at"][0].as_i64().unwrap_or(0),
                    p["at"][1].as_i64().unwrap_or(0),
                ];
                let h = 500_000;
                ring = [[-h, -h], [h, -h], [h, h], [-h, h]]
                    .iter()
                    .map(|d| at([c[0] + d[0], c[1] + d[1]]))
                    .collect();
            }
            let height = h["height_nm"].as_i64().unwrap_or(1_000_000) as f32 * 1e-9;
            let z = if bottom {
                [-thickness - height, -thickness]
            } else {
                [0.0, height]
            };
            Some(Placeholder {
                reason: h["reason"].as_str().unwrap_or("no_model").to_owned(),
                error: h.get("error").cloned(),
                ring,
                z,
            })
        }
    };
    Ok(Part3d {
        reference,
        designator: p["designator"].as_str().unwrap_or_default().to_owned(),
        bottom,
        dnp: p["dnp"].as_bool().unwrap_or(false),
        models,
        placeholder,
    })
}

/// A contour of lines and three-point arcs, its arcs flattened: its
/// points, the closing one left off.
pub fn contour(v: &Value) -> Option<Vec<[i64; 2]>> {
    let pt = |p: &Value| Some([p[0].as_i64()?, p[1].as_i64()?]);
    let start = pt(&v["start"])?;
    let mut out = vec![start];
    let mut from = start;
    for e in v["edges"].as_array()? {
        let to = pt(&e["to"])?;
        if e["type"] == "arc" {
            let mid = pt(&e["mid"])?;
            out.extend(arc(from, mid, to));
        } else {
            out.push(to);
        }
        from = to;
    }
    if out.len() > 1 && out.last() == out.first() {
        out.pop();
    }
    (out.len() >= 3).then_some(out)
}

/// The points after `a` along the arc through `a`, `m` and `b`, ending
/// at `b`; a straight line when the three are in line.
fn arc(a: [i64; 2], m: [i64; 2], b: [i64; 2]) -> Vec<[i64; 2]> {
    let f = |p: [i64; 2]| [p[0] as f64, p[1] as f64];
    let (pa, pm, pb) = (f(a), f(m), f(b));
    let d = 2.0 * (pa[0] * (pm[1] - pb[1]) + pm[0] * (pb[1] - pa[1]) + pb[0] * (pa[1] - pm[1]));
    if d.abs() < 1.0 {
        return vec![m, b];
    }
    let sq = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
    let cx = (sq(pa) * (pm[1] - pb[1]) + sq(pm) * (pb[1] - pa[1]) + sq(pb) * (pa[1] - pm[1])) / d;
    let cy = (sq(pa) * (pb[0] - pm[0]) + sq(pm) * (pa[0] - pb[0]) + sq(pb) * (pm[0] - pa[0])) / d;
    let r = ryu_math::hypot(pa[0] - cx, pa[1] - cy);
    let ang = |p: [f64; 2]| ryu_math::atan2(p[1] - cy, p[0] - cx);
    let tau = 2.0 * std::f64::consts::PI;
    let (t0, t1) = (ang(pa), ang(pb));
    // Counter-clockwise when the mid point lies on the way from a to b
    // turning left.
    let ccw = d > 0.0;
    let norm = |x: f64| x.rem_euclid(tau);
    let sweep = if ccw { norm(t1 - t0) } else { -norm(t0 - t1) };
    let sweep = if sweep == 0.0 {
        if ccw { tau } else { -tau }
    } else {
        sweep
    };
    let n = ((sweep.abs() / tau * CIRCLE as f64).ceil() as usize).max(2);
    let mut out = Vec::with_capacity(n);
    for i in 1..n {
        let t = t0 + sweep * i as f64 / n as f64;
        let (s, c) = ryu_math::sin_cos(t);
        out.push([(cx + r * c).round() as i64, (cy + r * s).round() as i64]);
    }
    out.push(b);
    out
}

/// A hole's ring: a circle, or a slot's two half circles.
fn hole_ring(h: &Value) -> Option<Vec<[i64; 2]>> {
    let a = [h["at"][0].as_i64()?, h["at"][1].as_i64()?];
    let r = h["drill_nm"].as_i64()? as f64 / 2.0;
    let b = match h.get("to") {
        Some(t) if !t.is_null() => [t[0].as_i64()?, t[1].as_i64()?],
        _ => a,
    };
    let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
    let base = ryu_math::atan2(dy, dx);
    let pi = std::f64::consts::PI;
    let at = |c: [i64; 2], t: f64| {
        let (s, k) = ryu_math::sin_cos(t);
        [
            (c[0] as f64 + r * k).round() as i64,
            (c[1] as f64 + r * s).round() as i64,
        ]
    };
    if a == b {
        return Some(
            (0..CIRCLE)
                .map(|i| at(a, 2.0 * pi * i as f64 / CIRCLE as f64))
                .collect(),
        );
    }
    // From b's side round its end, then back round a's.
    let half = CIRCLE / 2;
    let mut out = Vec::with_capacity(CIRCLE + 2);
    for i in 0..=half {
        out.push(at(b, base - pi / 2.0 + pi * i as f64 / half as f64));
    }
    for i in 0..=half {
        out.push(at(a, base + pi / 2.0 + pi * i as f64 / half as f64));
    }
    Some(out)
}

/// The box of a ring, nm.
fn bounds(ring: &[[i64; 2]]) -> [i64; 4] {
    ring.iter()
        .fold([i64::MAX, i64::MAX, i64::MIN, i64::MIN], |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        })
}

/// Twice a ring's signed area: positive when it runs counter-clockwise.
fn signed_area(ring: &[[i64; 2]]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64
        })
        .sum()
}

/// The unit normal of edge `a` to `b`, in the plane: to its right when
/// `right` (out of a counter-clockwise ring), else to its left.
fn normal(a: [f32; 2], b: [f32; 2], right: bool) -> V3 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    let (nx, ny) = (dy / len, -dx / len);
    if right {
        [nx, ny, 0.0]
    } else {
        [-nx, -ny, 0.0]
    }
}

impl Board3d {
    /// The faces' fans at height `z`: each ring fanned from its first
    /// point, for the stencil (front faces add, back faces take away).
    pub fn fans(&self, z: f32) -> Vec<V3> {
        let mut out = Vec::new();
        for r in &self.rings {
            for i in 1..r.len().saturating_sub(1) {
                for p in [r[0], r[i], r[i + 1]] {
                    out.push([p[0], p[1], z]);
                }
            }
        }
        out
    }

    /// The box's size in metres, x and y.
    pub fn size(&self) -> [f64; 2] {
        [
            (self.bbox_nm[2] - self.bbox_nm[0]) as f64 * 1e-9,
            (self.bbox_nm[3] - self.bbox_nm[1]) as f64 * 1e-9,
        ]
    }
}

/// A mask's or silkscreen's colour by its word (ryueda 19.D's).
pub fn colour_word(word: &str) -> Option<[u8; 3]> {
    Some(match word {
        "green" => [20, 95, 45],
        "red" => [150, 25, 25],
        "yellow" => [200, 170, 30],
        "blue" => [20, 55, 130],
        "white" => [235, 235, 230],
        "black" => [22, 22, 24],
        "purple" => [80, 40, 110],
        _ => return None,
    })
}

/// Exposed copper's colour under finish `word`: gold, tin-silver, or
/// copper under OSP; tin-silver when the board says none.
pub fn finish_colour(word: Option<&str>) -> [u8; 3] {
    match word {
        Some("enig" | "enepig" | "hard_gold") => [212, 175, 90],
        Some("osp") => [205, 125, 80],
        _ => [200, 200, 200],
    }
}

/// How a face's texture is drawn by the Board pass: the mask's colour
/// under everything, then the side's copper under the mask, its mask
/// openings in the finish's colour, and its silk; layers `hidden` are
/// left out (the copper's leaves the bare mask).
pub struct Skin {
    pub background: [u8; 3],
    /// As the Board pass takes them: name, colour, alpha, cut.
    pub layers: Vec<(String, [u8; 3], u8, bool)>,
}

pub fn skin(b: &Board3d, bottom: bool, hidden: &dyn Fn(&str) -> bool) -> Skin {
    let side = if bottom { "bottom" } else { "top" };
    let mask = b
        .mask_colour
        .as_deref()
        .and_then(colour_word)
        .unwrap_or([20, 95, 45]);
    let silk = b
        .silk_colour
        .as_deref()
        .and_then(colour_word)
        .unwrap_or([235, 235, 230]);
    // Copper under the mask: the mask a third of the way to copper.
    let under = [0, 1, 2].map(|k| ((u16::from(mask[k]) * 2 + u16::from(COPPER[k])) / 3) as u8);
    let layers = [
        (format!("copper.{side}"), under),
        (format!("mask.{side}"), finish_colour(b.finish.as_deref())),
        (format!("silk.{side}"), silk),
    ]
    .into_iter()
    .filter(|(name, _)| !hidden(name))
    .map(|(name, colour)| (name, colour, 255, false))
    .collect();
    Skin {
        background: mask,
        layers,
    }
}

/// The longer side of a face's texture, in pixels: twice what the board
/// covers of a view `height` pixels tall, rounded up to a power of two
/// (its zoom octave), from 512 to 8192 or `max`.
pub fn texture_side(orbit: &Orbit, board: [f64; 2], height: f64, max: u32) -> u32 {
    let long = board[0].max(board[1]);
    let seen = height * long / (2.0 * orbit.distance * ryu_math::tan(FOV / 2.0));
    let want = (2.0 * seen).clamp(512.0, 8192.0) as u32;
    want.next_power_of_two().min(8192).min(max.max(1))
}

/// A body without a look: grey.
pub const GREY: [u8; 3] = [170, 170, 170];

/// One corner of a drawn mesh: where, its normal, its colour (sRGB) and
/// opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshVertex {
    pub pos: V3,
    pub normal: V3,
    pub colour: [u8; 4],
}

/// `#rrggbb` as bytes.
pub fn hex_colour(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

/// A look's colour and opacity, over `under`.
fn look_of(v: &Value, under: [u8; 4]) -> [u8; 4] {
    let mut c = under;
    if let Some(rgb) = v["colour"].as_str().and_then(hex_colour) {
        c[..3].copy_from_slice(&rgb);
    }
    if let Some(o) = v["opacity"].as_f64() {
        c[3] = (o.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    c
}

/// Every triangle of `bodies` as three corners, coloured by `looks`
/// (`appearance.get`'s `solids`: the body's look by its feature, or in
/// order when none names it, then each face's by its name); a body
/// without one is grey.
pub fn mesh_vertices(bodies: &[ryu_mcad::mesh::WireBody], looks: &Value) -> Vec<MeshVertex> {
    let looks: Vec<&Value> = looks
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    for (i, b) in bodies.iter().enumerate() {
        let Ok(m) = &b.mesh else { continue };
        let look = looks
            .iter()
            .find(|l| l["solid"].as_str() == Some(b.feature.as_str()))
            .or_else(|| (looks.len() == bodies.len()).then(|| &looks[i]))
            .copied();
        let base = look.map_or([GREY[0], GREY[1], GREY[2], 255], |l| {
            look_of(l, [GREY[0], GREY[1], GREY[2], 255])
        });
        let mut colours = vec![base; m.triangles.len()];
        if let Some(faces) = look.and_then(|l| l["faces"].as_object()) {
            for f in &m.faces {
                if let Some(fl) = faces.get(&ryu_mcad::mesh::name_hex(&f.name)) {
                    let c = look_of(fl, base);
                    let (a, z) = (f.triangles.0 as usize, f.triangles.1 as usize);
                    for x in colours.iter_mut().take(z.min(m.triangles.len())).skip(a) {
                        *x = c;
                    }
                }
            }
        }
        for (t, colour) in m.triangles.iter().zip(colours) {
            for c in t {
                let (p, normal) = m.corners[*c as usize];
                let q = m.positions[p as usize];
                out.push(MeshVertex {
                    pos: [0, 1, 2].map(|k| (m.origin[k] + f64::from(q[k])) as f32),
                    normal,
                    colour,
                });
            }
        }
    }
    out
}

/// A mesh ready to draw: its triangles for picking, and its corners,
/// the opaque ones first.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MeshDraw {
    pub geom: MeshGeom,
    pub vertices: Vec<MeshVertex>,
    /// How many of `vertices` are opaque; the rest are translucent.
    pub opaque: usize,
}

impl MeshDraw {
    /// `board.model_mesh`'s bodies and looks.
    pub fn new(bodies: &[ryu_mcad::mesh::WireBody], looks: &Value) -> MeshDraw {
        let all = mesh_vertices(bodies, looks);
        let mut vertices = Vec::with_capacity(all.len());
        // A triangle's corners share its colour: split whole triangles.
        let (opaque, glass): (Vec<_>, Vec<_>) = all.chunks(3).partition(|t| t[0].colour[3] == 255);
        vertices.extend(opaque.iter().flat_map(|t| t.iter().copied()));
        let n = vertices.len();
        vertices.extend(glass.iter().flat_map(|t| t.iter().copied()));
        MeshDraw {
            geom: MeshGeom::from_wire(bodies),
            vertices,
            opaque: n,
        }
    }
}

/// How a part is drawn this frame: the part (by its index in
/// [`Board3d::parts`]), whether as a ghost, and the colour it is marked
/// in when selected or hovered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown3d {
    pub part: usize,
    pub ghost: bool,
    pub marked: Option<[u8; 3]>,
}

/// A placeholder's colour: amber, translucent and hatched.
pub const PLACEHOLDER: [u8; 3] = [230, 160, 40];
/// Why a part's model isn't drawn, for its placeholder: `e`'s message,
/// then what is behind it (ryucad's own error, or the mesher's `reason`
/// and `cause`) and how often it was tried (#2589).
pub fn why(e: &Value) -> String {
    let Some(message) = e["message"].as_str() else {
        return e.to_string();
    };
    let d = &e["details"];
    let mut out = message.to_owned();
    if let Some(own) = d["error"]["message"].as_str() {
        out.push_str(&format!("\nryucad: {own}"));
    } else {
        let what = match d["reason"].as_str() {
            Some("timeout") => Some("ryucad took too long and was stopped"),
            Some("spawn") => Some("ryucad couldn't be started"),
            Some("output") => Some("ryucad's answer couldn't be read"),
            _ => None,
        };
        match (what, d["cause"].as_str()) {
            (Some(w), Some(c)) => out.push_str(&format!("\n{w}: {c}")),
            (Some(w), None) => out.push_str(&format!("\n{w}")),
            (None, _) => {}
        }
    }
    if let Some(n) = d["tries"].as_u64() {
        out.push_str(&format!("\nTried {n} times"));
    }
    out
}

/// A placeholder's opacity.
pub const PLACEHOLDER_ALPHA: u8 = 90;
/// A ghost's opacity: a DNP part shown as a ghost.
pub const GHOST_ALPHA: f32 = 0.25;

/// How DNP parts are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Dnp {
    Shown,
    #[default]
    Ghost,
    Hidden,
}

impl Dnp {
    pub const ALL: [Dnp; 3] = [Dnp::Shown, Dnp::Ghost, Dnp::Hidden];

    pub fn title(self) -> &'static str {
        match self {
            Dnp::Shown => "Shown",
            Dnp::Ghost => "Ghost",
            Dnp::Hidden => "Hidden",
        }
    }
}

/// The layers a face's skin draws, which the tile can hide.
pub const SKIN_LAYERS: [&str; 6] = [
    "copper.top",
    "mask.top",
    "silk.top",
    "copper.bottom",
    "mask.bottom",
    "silk.bottom",
];

/// The 3D tile's controls, the window's alone.
#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    /// Parts drawn at all.
    pub components: bool,
    pub dnp: Dnp,
    /// Skin layers hidden.
    pub hidden: std::collections::BTreeSet<String>,
    /// The bare board's opacity, 0.1 to 1.
    pub substrate: f32,
}

impl Default for Controls {
    fn default() -> Controls {
        Controls {
            components: true,
            dnp: Dnp::default(),
            hidden: Default::default(),
            substrate: 1.0,
        }
    }
}

/// A selected part's colour in 3D, as the Board tile marks a selection.
pub const SELECTED: [u8; 3] = [255, 140, 0];
/// A hovered part's.
pub const HOVERED: [u8; 3] = [90, 170, 255];

impl Controls {
    /// The parts of `b` drawn, each with how: none without components,
    /// DNP ones as the DNP control says, those `selected` or `hovered`
    /// marked, by themselves or by one of their pads (#2015).
    pub fn shown(&self, b: &Board3d, selected: &[String], hovered: Option<&str>) -> Vec<Shown3d> {
        if !self.components {
            return Vec::new();
        }
        // `b:R1`, or its pad `b:R1/1`; not `b:R10`.
        let names = |r: &str, part: &str| {
            r.strip_prefix(part)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        b.parts
            .iter()
            .enumerate()
            .filter(|(_, p)| !(p.dnp && self.dnp == Dnp::Hidden))
            .map(|(part, p)| Shown3d {
                part,
                ghost: p.dnp && self.dnp == Dnp::Ghost,
                marked: if selected.iter().any(|r| names(r, &p.reference)) {
                    Some(SELECTED)
                } else if hovered.is_some_and(|r| names(r, &p.reference)) {
                    Some(HOVERED)
                } else {
                    None
                },
            })
            .collect()
    }

    /// Whether part `p` can be picked: drawn and not a hidden DNP.
    pub fn pickable(&self, p: &Part3d) -> bool {
        self.components && !(p.dnp && self.dnp == Dnp::Hidden)
    }

    pub fn layer_hidden(&self, name: &str) -> bool {
        self.hidden.contains(name)
    }

    pub fn set_layer(&mut self, name: &str, on: bool) {
        if on {
            self.hidden.remove(name);
        } else {
            self.hidden.insert(name.to_owned());
        }
    }
}

/// What the window holds for the 3D tile (ryueda 19.F): the board it
/// shows, built from `board.model3d`, and the meshes it has, by key.
/// The camera is the window's alone, never sent.
#[derive(Default)]
pub struct View3d {
    /// The 3D tile is open: `model3d` is followed.
    pub open: bool,
    /// The board asked for, by ID.
    pub board: Option<String>,
    pub model: Option<Board3d>,
    /// `board.model3d`'s refusal, which greys the tile.
    pub error: Option<ryu_doc::error::Error>,
    /// Asked again when the ask in flight is answered.
    pub due: bool,
    /// The next ask is for the whole board, not since its token.
    pub whole: bool,
    pub meshes: BTreeMap<String, std::sync::Arc<MeshDraw>>,
    /// A mesh's error: its `model3d.meshed`'s, or why its bytes were
    /// refused.
    pub mesh_errors: BTreeMap<String, Value>,
    pub orbit: Option<Orbit>,
    pub controls: Controls,
    /// The tile was asked for ([`crate::core::window::Window::open_3d`]).
    pub asked_open: bool,
}

impl View3d {
    /// The meshes the answer says are cached that the window lacks.
    pub fn wanted(&self) -> Vec<String> {
        self.model
            .iter()
            .flat_map(|m| &m.meshes)
            .filter(|(k, s)| s == "cached" && !self.meshes.contains_key(k))
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Why no part's model can be drawn, said once for the board: no
    /// ryucad, or one too old.
    pub fn no_models(&self) -> Option<&str> {
        if self.no_mesher() {
            return Some("Install ryucad to see the parts' models");
        }
        self.model.as_ref()?.mesher_error.as_deref()
    }

    /// Whether ryueda found no mesher: every mesh says `no_mesher`.
    pub fn no_mesher(&self) -> bool {
        self.model
            .as_ref()
            .is_some_and(|m| !m.meshes.is_empty() && m.meshes.iter().all(|(_, s)| s == "no_mesher"))
    }
}

/// A mesh as the 3D tile holds it for picking and drawing: every body's
/// triangles in the mesh's own metres, and their box.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MeshGeom {
    pub triangles: Vec<[V3; 3]>,
    pub lo: V3,
    pub hi: V3,
}

impl MeshGeom {
    /// The triangles of `bodies` (a body with no mesh draws nothing).
    pub fn from_wire(bodies: &[ryu_mcad::mesh::WireBody]) -> MeshGeom {
        let mut triangles = Vec::new();
        for b in bodies {
            let Ok(m) = &b.mesh else { continue };
            let at = |c: u32| -> V3 {
                let p = m.positions[m.corners[c as usize].0 as usize];
                [0, 1, 2].map(|k| (m.origin[k] + f64::from(p[k])) as f32)
            };
            triangles.extend(m.triangles.iter().map(|t| t.map(at)));
        }
        MeshGeom::of(triangles)
    }

    /// A mesh of `triangles`, boxed.
    pub fn of(triangles: Vec<[V3; 3]>) -> MeshGeom {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for p in triangles.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        MeshGeom { triangles, lo, hi }
    }
}

/// A standard view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Top,
    Bottom,
    Iso,
    Side,
}

impl View {
    pub const ALL: [View; 4] = [View::Top, View::Bottom, View::Iso, View::Side];

    pub fn title(self) -> &'static str {
        match self {
            View::Top => "Top",
            View::Bottom => "Bottom",
            View::Iso => "Iso",
            View::Side => "Side",
        }
    }
}

/// The 3D tile's vertical field of view: 30°.
pub const FOV: f64 = std::f64::consts::PI / 6.0;

/// A ray from `origin` along the unit `dir`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: [f64; 3],
    pub dir: [f64; 3],
}

/// The 3D tile's camera, window-only and never sent: it looks at
/// `target` from `distance` away, turned `yaw` about z and raised
/// `pitch` (radians; a pitch of a quarter turn looks straight down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub target: [f64; 3],
    pub distance: f64,
    pub yaw: f64,
    pub pitch: f64,
}

impl Default for Orbit {
    fn default() -> Orbit {
        let mut o = Orbit {
            target: [0.0; 3],
            distance: 0.1,
            yaw: 0.0,
            pitch: 0.0,
        };
        o.view(View::Iso);
        o
    }
}

const QUARTER: f64 = std::f64::consts::FRAC_PI_2;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Orbit {
    /// Turns to a standard view, keeping the target and distance. Top
    /// shows +y up; Bottom is mirrored as the Board tile shows it.
    pub fn view(&mut self, v: View) {
        let (yaw, pitch) = match v {
            View::Top => (-QUARTER, QUARTER),
            View::Bottom => (QUARTER, -QUARTER),
            View::Iso => (-QUARTER - 0.6, 0.6),
            View::Side => (-QUARTER, 0.0),
        };
        self.yaw = yaw;
        self.pitch = pitch;
    }

    /// The unit vector from the target to the eye.
    fn back(&self) -> [f64; 3] {
        let (sy, cy) = ryu_math::sin_cos(self.yaw);
        let (sp, cp) = ryu_math::sin_cos(self.pitch);
        [cp * cy, cp * sy, sp]
    }

    pub fn eye(&self) -> [f64; 3] {
        add(self.target, mul(self.back(), self.distance))
    }

    /// The camera's right, up and forward, unit vectors.
    pub fn basis(&self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let (sy, cy) = ryu_math::sin_cos(self.yaw);
        let right = [-sy, cy, 0.0];
        let forward = mul(self.back(), -1.0);
        (right, cross(right, forward), forward)
    }

    /// Fits the box `lo`..`hi` in a view `aspect` wide, from where it
    /// looks.
    pub fn fit(&mut self, lo: [f64; 3], hi: [f64; 3], aspect: f64) {
        self.target = mul(add(lo, hi), 0.5);
        let r = 0.5 * ryu_math::sqrt(dot(sub(hi, lo), sub(hi, lo))).max(1e-6);
        let half = (FOV / 2.0).min(ryu_math::atan2(ryu_math::tan(FOV / 2.0) * aspect, 1.0));
        self.distance = r / ryu_math::sin(half);
    }

    /// A drag of `dx`, `dy` points turns it.
    pub fn drag_orbit(&mut self, dx: f64, dy: f64) {
        self.yaw -= dx * 0.01;
        self.pitch = (self.pitch + dy * 0.01).clamp(-QUARTER, QUARTER);
    }

    /// A drag of `dx`, `dy` points on a view `height` points tall moves
    /// the target with the pointer.
    pub fn drag_pan(&mut self, dx: f64, dy: f64, height: f64) {
        let (right, up, _) = self.basis();
        let per = 2.0 * self.distance * ryu_math::tan(FOV / 2.0) / height.max(1.0);
        self.target = add(self.target, add(mul(right, -dx * per), mul(up, dy * per)));
    }

    /// Zooms by `factor` (below 1 nearer) keeping the point under `ndc`
    /// (x right, y up, each -1 to 1) where it is on the screen.
    pub fn zoom_at(&mut self, ndc: [f64; 2], aspect: f64, factor: f64) {
        let (right, up, _) = self.basis();
        let t = ryu_math::tan(FOV / 2.0) * self.distance;
        let p = add(
            self.target,
            add(mul(right, ndc[0] * t * aspect), mul(up, ndc[1] * t)),
        );
        self.target = add(p, mul(sub(self.target, p), factor));
        self.distance *= factor;
    }

    /// The view and projection, column-major, for wgpu's depth of 0 to 1.
    pub fn matrix(&self, aspect: f64) -> [[f32; 4]; 4] {
        let (r, u, f) = self.basis();
        let e = self.eye();
        let near = self.distance * 1e-3;
        let far = self.distance * 1e3;
        let fy = 1.0 / ryu_math::tan(FOV / 2.0);
        let fx = fy / aspect;
        // Clip = P · V, with V's rows r, u, -f and P a right-handed
        // perspective onto depth 0..1.
        let a = far / (near - far);
        let b = near * far / (near - far);
        let rows = [
            [fx * r[0], fx * r[1], fx * r[2], -fx * dot(r, e)],
            [fy * u[0], fy * u[1], fy * u[2], -fy * dot(u, e)],
            [-a * f[0], -a * f[1], -a * f[2], a * dot(f, e) + b],
            [f[0], f[1], f[2], -dot(f, e)],
        ];
        let mut m = [[0.0f32; 4]; 4];
        for (i, row) in rows.iter().enumerate() {
            for (j, x) in row.iter().enumerate() {
                m[j][i] = *x as f32;
            }
        }
        m
    }

    /// Where `p` shows in a view `aspect` wide, in normalised device
    /// coordinates (x right, y up); `None` behind the eye.
    pub fn project(&self, p: [f64; 3], aspect: f64) -> Option<[f64; 2]> {
        let (r, u, f) = self.basis();
        let d = sub(p, self.eye());
        let z = dot(d, f);
        if z <= 0.0 {
            return None;
        }
        let t = ryu_math::tan(FOV / 2.0);
        Some([dot(d, r) / (z * t * aspect), dot(d, u) / (z * t)])
    }

    /// The ray through `ndc` (x right, y up, each -1 to 1) in a view
    /// `aspect` wide.
    pub fn ray(&self, ndc: [f64; 2], aspect: f64) -> Ray {
        let (right, up, forward) = self.basis();
        let t = ryu_math::tan(FOV / 2.0);
        let d = add(
            forward,
            add(mul(right, ndc[0] * t * aspect), mul(up, ndc[1] * t)),
        );
        let n = ryu_math::sqrt(dot(d, d));
        Ray {
            origin: self.eye(),
            dir: mul(d, 1.0 / n),
        }
    }
}

/// Where `ray` enters the box `lo`..`hi`, if it does.
pub fn hit_box(ray: &Ray, lo: [f64; 3], hi: [f64; 3]) -> Option<f64> {
    let mut t0 = 0.0f64;
    let mut t1 = f64::MAX;
    for k in 0..3 {
        if ray.dir[k] == 0.0 {
            if ray.origin[k] < lo[k] || ray.origin[k] > hi[k] {
                return None;
            }
            continue;
        }
        let a = (lo[k] - ray.origin[k]) / ray.dir[k];
        let b = (hi[k] - ray.origin[k]) / ray.dir[k];
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    (t0 <= t1).then_some(t0)
}

/// Where `ray` meets triangle `t` (Möller–Trumbore), if it does.
pub fn hit_triangle(ray: &Ray, t: [[f64; 3]; 3]) -> Option<f64> {
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let p = cross(ray.dir, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-18 {
        return None;
    }
    let s = sub(ray.origin, t[0]);
    let u = dot(s, p) / det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(ray.dir, q) / det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let d = dot(e2, q) / det;
    (d >= 0.0).then_some(d)
}

/// How often `rings` go round `q`, counter-clockwise as positive.
fn winding(rings: &[Vec<[f32; 2]>], q: [f64; 2]) -> i32 {
    let mut n = 0;
    for r in rings {
        for (i, a) in r.iter().enumerate() {
            let a = a.map(f64::from);
            let b = r[(i + 1) % r.len()].map(f64::from);
            let side = (b[0] - a[0]) * (q[1] - a[1]) - (q[0] - a[0]) * (b[1] - a[1]);
            if a[1] <= q[1] && b[1] > q[1] && side > 0.0 {
                n += 1;
            } else if a[1] > q[1] && b[1] <= q[1] && side < 0.0 {
                n -= 1;
            }
        }
    }
    n
}

/// `p` through column-major `m`.
fn apply(m: &[[f32; 4]; 4], p: V3) -> [f64; 3] {
    [0, 1, 2].map(|i| {
        f64::from(m[0][i]) * f64::from(p[0])
            + f64::from(m[1][i]) * f64::from(p[1])
            + f64::from(m[2][i]) * f64::from(p[2])
            + f64::from(m[3][i])
    })
}

impl Board3d {
    /// Part `p`'s triangles in the scene: its models' through `meshes`
    /// (by key), and its placeholder's prism.
    pub fn triangles_of<'m>(
        p: &Part3d,
        meshes: &dyn Fn(&str) -> Option<&'m MeshGeom>,
    ) -> Vec<[[f64; 3]; 3]> {
        let mut tris = Vec::new();
        for i in &p.models {
            if let Some(g) = meshes(&i.key) {
                tris.extend(g.triangles.iter().map(|t| t.map(|q| apply(&i.matrix, q))));
            }
        }
        if let Some(h) = &p.placeholder {
            tris.extend(
                h.triangles()
                    .into_iter()
                    .map(|t| t.map(|q| q.map(f64::from))),
            );
        }
        tris
    }

    /// Where `ray` first meets the bare board: a face where the rings'
    /// winding is nonzero (so not in a hole or past the outline), or a
    /// wall.
    fn hit_board(&self, ray: &Ray) -> Option<f64> {
        let face = |z: f64| {
            if ray.dir[2] == 0.0 {
                return None;
            }
            let t = (z - ray.origin[2]) / ray.dir[2];
            let at = add(ray.origin, mul(ray.dir, t));
            (t >= 0.0 && winding(&self.rings, [at[0], at[1]]) != 0).then_some(t)
        };
        let wall = |q: &Quad| {
            let [a, b, c, d] = q.corners.map(|p| p.map(f64::from));
            hit_triangle(ray, [a, b, c]).or_else(|| hit_triangle(ray, [a, c, d]))
        };
        [face(0.0), face(-f64::from(self.thickness))]
            .into_iter()
            .flatten()
            .chain(self.walls.iter().filter_map(|(_, q)| wall(q)))
            .min_by(f64::total_cmp)
    }

    /// The nearest part `ray` meets: by its box first, then its
    /// triangles. Its reference, `<board>:R1`. A `solid` board hides the
    /// parts behind it, but for what a hole shows.
    pub fn pick<'m>(
        &self,
        ray: &Ray,
        meshes: &dyn Fn(&str) -> Option<&'m MeshGeom>,
        keep: &dyn Fn(&Part3d) -> bool,
        solid: bool,
    ) -> Option<String> {
        let board = solid.then(|| self.hit_board(ray)).flatten();
        let mut best: Option<(f64, &Part3d)> = None;
        for p in self.parts.iter().filter(|p| keep(p)) {
            let tris = Board3d::triangles_of(p, meshes);
            let mut lo = [f64::MAX; 3];
            let mut hi = [f64::MIN; 3];
            for q in tris.iter().flatten() {
                for k in 0..3 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
            let Some(enter) = hit_box(ray, lo, hi) else {
                continue;
            };
            if best.is_some_and(|(d, _)| enter > d) {
                continue;
            }
            if let Some(d) = tris
                .iter()
                .filter_map(|t| hit_triangle(ray, *t))
                .min_by(f64::total_cmp)
                && best.is_none_or(|(b, _)| d < b)
            {
                best = Some((d, p));
            }
        }
        best.filter(|(d, _)| board.is_none_or(|b| *d <= b))
            .map(|(_, p)| p.reference.clone())
    }

    /// The scene's box: the board and every part's placeholder, through
    /// `meshes` for its models.
    pub fn bounds<'m>(
        &self,
        meshes: &dyn Fn(&str) -> Option<&'m MeshGeom>,
    ) -> ([f64; 3], [f64; 3]) {
        let w = (self.bbox_nm[2] - self.bbox_nm[0]) as f64 * 0.5e-9;
        let h = (self.bbox_nm[3] - self.bbox_nm[1]) as f64 * 0.5e-9;
        let mut lo = [-w, -h, -f64::from(self.thickness)];
        let mut hi = [w, h, 0.0];
        for p in &self.parts {
            for q in Board3d::triangles_of(p, meshes).iter().flatten() {
                for k in 0..3 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
        }
        (lo, hi)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A 20 × 10 mm board 1.6 mm thick with one round hole, two copper
    /// layers and a core, and two parts: one modelled, one not.
    pub(crate) fn answer(plated: bool) -> Value {
        json!({
            "board": "board/b1",
            "token": "t1",
            "thickness_nm": 1_600_000,
            "outline": {"start": [0, 0], "edges": [
                {"type": "line", "to": [20_000_000, 0]},
                {"type": "line", "to": [20_000_000, 10_000_000]},
                {"type": "line", "to": [0, 10_000_000]},
                {"type": "line", "to": [0, 0]}
            ]},
            "holes": [{"key": "hole/h1", "at": [5_000_000, 5_000_000], "drill_nm": 1_000_000,
                       "plated": plated, "kind": "hole"}],
            "stackup": [
                {"kind": "copper", "name": "copper.top", "z_top_nm": 0, "z_bottom_nm": -35_000},
                {"kind": "dielectric", "form": "core", "z_top_nm": -35_000, "z_bottom_nm": -1_565_000},
                {"kind": "copper", "name": "copper.bottom", "z_top_nm": -1_565_000, "z_bottom_nm": -1_600_000}
            ],
            "parts": [
                {"ref": "b1:R1", "designator": "R1", "side": "top", "at": [15_000_000, 5_000_000],
                 "rotation_mdeg": 0,
                 "models": [{"key": "k1", "pose": {"r": [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
                                                    "t": [0.015, 0.005, 0.0]}}]},
                {"ref": "b1:U1", "designator": "U1", "side": "bottom", "at": [4_000_000, 4_000_000],
                 "rotation_mdeg": 0, "models": [],
                 "placeholder": {"reason": "no_model", "height_nm": 2_000_000,
                                 "outline": [[3_000_000, 3_000_000], [5_000_000, 3_000_000],
                                             [5_000_000, 5_000_000], [3_000_000, 5_000_000]]}}
            ],
            "meshes": [{"key": "k1", "state": "cached"}]
        })
    }

    #[test]
    fn a_rectangle_with_a_hole_has_a_wall_for_each_edge() {
        let b = Board3d::build(&answer(false)).unwrap();
        let outline = b.walls.iter().filter(|(w, _)| *w == Wall::Outline).count();
        let hole = b
            .walls
            .iter()
            .filter(|(w, _)| matches!(w, Wall::Hole { .. }))
            .count();
        assert_eq!(outline, 4);
        assert_eq!(hole, CIRCLE);
        assert_eq!(b.walls.len(), 4 + CIRCLE);
        // Three stackup bands along each of the outline's four edges.
        assert_eq!(b.bands.len(), 12);
    }

    #[test]
    fn the_faces_lie_at_zero_and_minus_the_thickness() {
        let b = Board3d::build(&answer(false)).unwrap();
        let t = 1.6e-3f32;
        assert!(b.top.as_ref().unwrap().corners.iter().all(|c| c[2] == 0.0));
        assert!(
            b.bottom
                .as_ref()
                .unwrap()
                .corners
                .iter()
                .all(|c| c[2] == -t)
        );
        for (_, q) in &b.walls {
            let z: Vec<f32> = q.corners.iter().map(|c| c[2]).collect();
            assert_eq!(z, [0.0, 0.0, -t, -t]);
        }
        // Centred: the box runs ±10 mm by ±5 mm.
        let c = b.top.unwrap().corners;
        assert!((c[0][0] + 0.01).abs() < 1e-7 && (c[2][1] - 0.005).abs() < 1e-7);
    }

    #[test]
    fn a_plated_holes_wall_is_copper_and_an_unplated_ones_substrate() {
        let colour = |plated| {
            Board3d::build(&answer(plated))
                .unwrap()
                .walls
                .iter()
                .find(|(w, _)| matches!(w, Wall::Hole { .. }))
                .unwrap()
                .1
                .colour
        };
        assert_eq!(colour(true), COPPER);
        assert_eq!(colour(false), SUBSTRATE);
    }

    #[test]
    fn walls_face_away_from_the_material() {
        let b = Board3d::build(&answer(false)).unwrap();
        for (w, q) in &b.walls {
            let mid = [
                (q.corners[0][0] + q.corners[1][0]) / 2.0,
                (q.corners[0][1] + q.corners[1][1]) / 2.0,
            ];
            let out = mid[0] * q.normal[0] + mid[1] * q.normal[1];
            match w {
                // Out of the board's centre.
                Wall::Outline => assert!(out > 0.0, "{q:?}"),
                // Into the hole: toward its centre, at (-5, 0) mm.
                _ => {
                    let to = [-0.005 - mid[0], -mid[1]];
                    assert!(to[0] * q.normal[0] + to[1] * q.normal[1] > 0.0, "{q:?}");
                }
            }
        }
    }

    #[test]
    fn a_model_is_moved_to_the_centre_and_a_placeholder_stands_below_a_bottom_part() {
        let b = Board3d::build(&answer(false)).unwrap();
        let r1 = b.part("b1:R1").unwrap();
        let m = r1.models[0].matrix;
        assert!(
            (m[3][0] - 0.005).abs() < 1e-7 && m[3][1].abs() < 1e-7,
            "{m:?}"
        );
        let u1 = b.part("b1:U1").unwrap();
        let ph = u1.placeholder.as_ref().unwrap();
        assert!(u1.bottom);
        assert_eq!(ph.z, [-1.6e-3 - 2e-3, -1.6e-3]);
        assert_eq!(ph.triangles().len(), 2 * 4 + 2 * 2);
        assert_eq!(b.meshes, vec![("k1".to_owned(), "cached".to_owned())]);
    }

    #[test]
    fn an_arc_is_flattened_through_its_mid_point() {
        // A half disc: a line along the bottom, an arc over the top.
        let c = contour(&json!({"start": [-1_000_000, 0], "edges": [
            {"type": "line", "to": [1_000_000, 0]},
            {"type": "arc", "mid": [0, 1_000_000], "to": [-1_000_000, 0]}
        ]}))
        .unwrap();
        assert_eq!(c.len(), 1 + CIRCLE / 2);
        for p in &c[1..] {
            let r = ryu_math::hypot(p[0] as f64, p[1] as f64);
            assert!((r - 1e6).abs() < 2.0 && p[1] >= 0, "{p:?}");
        }
    }

    #[test]
    fn top_looks_down_minus_z_and_bottom_up_mirrored() {
        let mut o = Orbit::default();
        o.view(View::Top);
        let (r, u, f) = o.basis();
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-12);
        assert!(near(f, [0.0, 0.0, -1.0]), "{f:?}");
        assert!(near(r, [1.0, 0.0, 0.0]) && near(u, [0.0, 1.0, 0.0]));
        o.view(View::Bottom);
        let (r, u, f) = o.basis();
        assert!(near(f, [0.0, 0.0, 1.0]) && near(r, [-1.0, 0.0, 0.0]) && near(u, [0.0, 1.0, 0.0]));
    }

    #[test]
    fn the_centre_ray_of_a_fitted_top_view_hits_the_boards_centre() {
        let b = Board3d::build(&answer(false)).unwrap();
        let (lo, hi) = b.bounds(&|_| None);
        let mut o = Orbit::default();
        o.view(View::Top);
        o.fit(lo, hi, 1.5);
        let ray = o.ray([0.0, 0.0], 1.5);
        // Down to the top face, z = 0.
        let t = -ray.origin[2] / ray.dir[2];
        let at = add(ray.origin, mul(ray.dir, t));
        assert!(at[0].abs() < 1e-9 && at[1].abs() < 1e-9, "{at:?}");
        // The board's box projects inside the screen.
        let m = o.matrix(1.5);
        for c in [[lo[0], lo[1], 0.0], [hi[0], hi[1], 0.0]] {
            let p = c.map(|x| x as f32);
            let clip: Vec<f64> = (0..4)
                .map(|i| {
                    (0..3)
                        .map(|k| f64::from(m[k][i]) * f64::from(p[k]))
                        .sum::<f64>()
                        + f64::from(m[3][i])
                })
                .collect();
            let (x, y, z) = (clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]);
            assert!(
                x.abs() <= 1.0 && y.abs() <= 1.0 && (0.0..=1.0).contains(&z),
                "{clip:?}"
            );
        }
    }

    #[test]
    fn of_two_stacked_boxes_pick_returns_the_nearer() {
        // Two cubes, a millimetre each: k1 sitting on the board, k2 on it.
        let cube = |z0: f32| {
            let (a, b) = (-0.0005f32, 0.0005f32);
            let (z1, z2) = (z0, z0 + 0.001);
            MeshGeom::of(vec![
                [[a, a, z2], [b, a, z2], [b, b, z2]],
                [[a, a, z2], [b, b, z2], [a, b, z2]],
                [[a, a, z1], [b, b, z1], [b, a, z1]],
                [[a, a, z1], [a, b, z1], [b, b, z1]],
            ])
        };
        let (low, high) = (cube(0.0), cube(0.001));
        let mut v = answer(false);
        v["parts"][1] = json!({"ref": "b1:R2", "designator": "R2", "side": "top",
            "at": [15_000_000, 5_000_000], "rotation_mdeg": 0,
            "models": [{"key": "k2", "pose": {"r": [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
                                              "t": [0.015, 0.005, 0.0]}}]});
        let b = Board3d::build(&v).unwrap();
        let meshes = |k: &str| -> Option<&MeshGeom> {
            match k {
                "k1" => Some(&low),
                "k2" => Some(&high),
                _ => None,
            }
        };
        let mut o = Orbit::default();
        o.view(View::Top);
        o.target = [0.005, 0.0, 0.0];
        let down = o.ray([0.0, 0.0], 1.0);
        assert_eq!(
            b.pick(&down, &meshes, &|_| true, false).as_deref(),
            Some("b1:R2")
        );
        o.view(View::Bottom);
        o.target = [0.005, 0.0, -0.01];
        let up = o.ray([0.0, 0.0], 1.0);
        assert_eq!(
            b.pick(&up, &meshes, &|_| true, false).as_deref(),
            Some("b1:R1")
        );
        // Hidden parts aren't picked.
        assert_eq!(
            b.pick(&down, &meshes, &|p| p.reference != "b1:R2", false)
                .as_deref(),
            Some("b1:R1")
        );
    }

    /// A part over the board isn't picked from below through the board,
    /// as it isn't seen; through a hole it is.
    #[test]
    fn a_solid_board_hides_the_part_behind_it() {
        let slab = MeshGeom::of(vec![
            [
                [-0.002, -0.002, 0.001],
                [0.002, -0.002, 0.001],
                [0.002, 0.002, 0.001],
            ],
            [
                [-0.002, -0.002, 0.001],
                [0.002, 0.002, 0.001],
                [-0.002, 0.002, 0.001],
            ],
        ]);
        let meshes = |k: &str| (k == "k1").then_some(&slab);
        let mut v = answer(false);
        // Over the hole, which is 1 mm across.
        v["parts"][0]["models"][0]["pose"]["t"] = json!([0.005, 0.005, 0.0]);
        let b = Board3d::build(&v).unwrap();
        let ray = |x: f64, z: f64| Ray {
            origin: [x, 0.0, z],
            dir: [0.0, 0.0, if z > 0.0 { -1.0 } else { 1.0 }],
        };
        let pick = |r: Ray, solid| b.pick(&r, &meshes, &|_| true, solid);
        assert_eq!(pick(ray(-0.0038, 0.1), true).as_deref(), Some("b1:R1"));
        assert_eq!(pick(ray(-0.0038, -0.1), true), None, "through the board");
        assert_eq!(pick(ray(-0.0047, -0.1), true).as_deref(), Some("b1:R1"));
        // A translucent board hides nothing.
        assert_eq!(pick(ray(-0.0038, -0.1), false).as_deref(), Some("b1:R1"));
        // Edge on, the board's wall is in the way.
        let mut low = v.clone();
        low["parts"][0]["models"][0]["pose"]["t"] = json!([0.005, 0.005, -0.002]);
        let b = Board3d::build(&low).unwrap();
        let along = Ray {
            origin: [-0.1, 0.0003, -0.0005],
            dir: [1.0, 0.0, -0.005],
        };
        assert!(b.hit_board(&along).is_some_and(|d| (d - 0.09).abs() < 1e-6));
    }

    #[test]
    fn a_ray_missing_every_part_picks_nothing() {
        let b = Board3d::build(&answer(false)).unwrap();
        let ray = Ray {
            origin: [1.0, 1.0, 1.0],
            dir: [0.0, 0.0, -1.0],
        };
        assert_eq!(b.pick(&ray, &|_| None, &|_| true, true), None);
        // The placeholder's prism is picked from below.
        let ray = Ray {
            origin: [-0.006, -0.001, -0.1],
            dir: [0.0, 0.0, 1.0],
        };
        assert_eq!(
            b.pick(&ray, &|_| None, &|_| true, true).as_deref(),
            Some("b1:U1")
        );
    }

    #[test]
    fn zooming_at_a_point_keeps_it_under_the_pointer() {
        let mut o = Orbit::default();
        o.view(View::Top);
        o.distance = 0.1;
        let at = |o: &Orbit| {
            let r = o.ray([0.5, -0.25], 1.5);
            let t = -r.origin[2] / r.dir[2];
            add(r.origin, mul(r.dir, t))
        };
        let before = at(&o);
        o.zoom_at([0.5, -0.25], 1.5, 0.5);
        let after = at(&o);
        assert!(
            (0..2).all(|k| (before[k] - after[k]).abs() < 1e-9),
            "{before:?} {after:?}"
        );
        assert!((o.distance - 0.05).abs() < 1e-12);
        // A point projected and cast back lies on its ray.
        let p = [0.003, -0.002, 0.0];
        let q = o.project(p, 1.5).unwrap();
        let r = o.ray(q, 1.5);
        let t = -r.origin[2] / r.dir[2];
        let at = add(r.origin, mul(r.dir, t));
        assert!((0..3).all(|k| (at[k] - p[k]).abs() < 1e-9), "{at:?}");
    }

    #[test]
    fn the_faces_fans_wind_to_one_on_the_board_and_zero_in_its_hole() {
        let b = Board3d::build(&answer(false)).unwrap();
        assert_eq!(b.rings.len(), 2);
        let fans = b.fans(0.0);
        // Winding at a point: +1 for each counter-clockwise triangle over
        // it, -1 for each clockwise one.
        let winding = |q: [f32; 2]| -> i32 {
            fans.chunks(3)
                .map(|t| {
                    let area = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                        - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]);
                    let side = |a: V3, b: V3| {
                        (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0])
                    };
                    let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
                    let inside = s.iter().all(|x| *x > 0.0) || s.iter().all(|x| *x < 0.0);
                    if inside { area.signum() as i32 } else { 0 }
                })
                .sum()
        };
        assert_eq!(winding([0.007, 0.002]), 1);
        // The hole is at (-5, 0) mm from the centre.
        assert_eq!(winding([-0.005, 0.0001]), 0);
    }

    #[test]
    fn a_skin_is_the_mask_under_copper_openings_and_silk() {
        let mut b = Board3d::build(&answer(false)).unwrap();
        b.mask_colour = Some("black".into());
        b.finish = Some("enig".into());
        let s = skin(&b, true, &|l| l == "silk.bottom");
        assert_eq!(s.background, [22, 22, 24]);
        let names: Vec<&str> = s.layers.iter().map(|l| l.0.as_str()).collect();
        assert_eq!(names, ["copper.bottom", "mask.bottom"]);
        assert_eq!(s.layers[1].1, [212, 175, 90]);
    }

    #[test]
    fn a_faces_texture_grows_by_octaves_as_the_board_nears() {
        let mut o = Orbit::default();
        o.view(View::Top);
        o.distance = 1.0;
        let far = texture_side(&o, [0.02, 0.01], 800.0, 16384);
        o.distance = 0.05;
        let near = texture_side(&o, [0.02, 0.01], 800.0, 16384);
        assert_eq!(far, 512);
        assert!(
            near > far && near.is_power_of_two() && near <= 8192,
            "{near}"
        );
        assert_eq!(texture_side(&o, [0.2, 0.1], 800.0, 16384), 8192);
        assert_eq!(texture_side(&o, [0.2, 0.1], 800.0, 2048), 2048);
    }

    #[test]
    fn a_meshs_colours_come_from_its_looks_and_grey_without() {
        use ryu_mcad::mesh::{WireBody, WireFace, WireMesh};
        let body = |feature: &str| WireBody {
            feature: feature.into(),
            hash: "h".into(),
            mesh: Ok(WireMesh {
                origin: [0.0, 0.0, 1.0],
                chord: 0.0,
                angle: 0.0,
                positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                corners: vec![
                    (0, [0.0, 0.0, 1.0]),
                    (1, [0.0, 0.0, 1.0]),
                    (2, [0.0, 0.0, 1.0]),
                ],
                triangles: vec![[0, 1, 2], [0, 2, 1]],
                faces: vec![WireFace {
                    name: [1; 16],
                    corners: (0, 3),
                    triangles: (1, 2),
                }],
                edges: vec![],
                vertices: vec![],
                faults: vec![],
            }),
        };
        let bodies = [body("a"), body("b")];
        let face = ryu_mcad::mesh::name_hex(&[1; 16]);
        let looks = json!([
            {"solid": "b", "colour": "#ff0000", "opacity": 0.5,
             "faces": {face: {"colour": "#0000ff"}}}
        ]);
        let v = mesh_vertices(&bodies, &looks);
        assert_eq!(v.len(), 12);
        assert_eq!(v[0].colour, [170, 170, 170, 255]);
        assert_eq!(v[0].pos, [0.0, 0.0, 1.0]);
        assert_eq!(v[6].colour, [255, 0, 0, 128]);
        assert_eq!(v[9].colour, [0, 0, 255, 128]);
        assert_eq!(hex_colour("#0a0B0c"), Some([10, 11, 12]));
        assert_eq!(hex_colour("red"), None);
    }

    #[test]
    fn a_placeholder_says_what_went_wrong() {
        let e = |d: Value| json!({"code": "mesher_failed", "message": "no mesh", "details": d});
        assert_eq!(
            why(&e(
                json!({"reason": "spawn", "cause": "Too many open files", "tries": 4})
            )),
            "no mesh\nryucad couldn't be started: Too many open files\nTried 4 times"
        );
        assert_eq!(
            why(&e(json!({"reason": "timeout"}))),
            "no mesh\nryucad took too long and was stopped"
        );
        assert_eq!(
            why(&e(
                json!({"error": {"code": "step_unreadable", "message": "line 3"}})
            )),
            "no mesh\nryucad: line 3"
        );
        assert_eq!(why(&e(json!({"reason": "too_old"}))), "no mesh");
        assert_eq!(why(&json!("x")), "\"x\"");
    }

    #[test]
    fn controls_hide_parts_ghost_dnp_and_mark_the_selection() {
        let mut v = answer(false);
        v["parts"][1]["dnp"] = json!(true);
        let b = Board3d::build(&v).unwrap();
        let mut c = Controls::default();
        let s = c.shown(&b, &["b1:R1".to_owned()], Some("b1:U1"));
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].ghost, s[0].marked), (false, Some(SELECTED)));
        assert_eq!((s[1].ghost, s[1].marked), (true, Some(HOVERED)));
        // #2015: a part's pad marks the part, and no part whose name only
        // starts alike.
        let s = c.shown(&b, &["b1:R1/2".to_owned()], Some("b1:U1/1"));
        assert_eq!((s[0].marked, s[1].marked), (Some(SELECTED), Some(HOVERED)));
        let s = c.shown(&b, &["b1:R10/1".to_owned()], Some("b1:U12"));
        assert_eq!((s[0].marked, s[1].marked), (None, None));
        c.dnp = Dnp::Hidden;
        let s = c.shown(&b, &[], None);
        assert_eq!(s.iter().map(|x| x.part).collect::<Vec<_>>(), [0]);
        assert!(!c.pickable(&b.parts[1]) && c.pickable(&b.parts[0]));
        c.dnp = Dnp::Shown;
        assert!(c.shown(&b, &[], None).iter().all(|x| !x.ghost));
        c.components = false;
        assert!(c.shown(&b, &[], None).is_empty() && !c.pickable(&b.parts[0]));
    }

    #[test]
    fn controls_hide_skin_layers() {
        let b = Board3d::build(&answer(false)).unwrap();
        let mut c = Controls::default();
        c.set_layer("silk.top", false);
        let s = skin(&b, false, &|l| c.layer_hidden(l));
        let names: Vec<&str> = s.layers.iter().map(|l| l.0.as_str()).collect();
        assert_eq!(names, ["copper.top", "mask.top"]);
        c.set_layer("silk.top", true);
        assert_eq!(skin(&b, false, &|l| c.layer_hidden(l)).layers.len(), 3);
    }

    #[test]
    fn a_selected_part_is_outlined_round_its_model_and_its_placeholder() {
        // A unit box moved 2 along x and turned a quarter about z.
        let m = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [2.0, 0.0, 0.0, 1.0],
        ];
        let e = box_edges([0.0; 3], [1.0; 3], &m);
        assert_eq!(e.len(), 12);
        // Every edge is one long, and the corners are the turned box's.
        for [a, b] in &e {
            let d: f32 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
            assert!((d - 1.0).abs() < 1e-6, "{a:?} {b:?}");
        }
        assert!(e.iter().any(|[a, _]| *a == [2.0, 0.0, 0.0]));
        assert!(e.iter().flatten().any(|p| *p == [1.0, 1.0, 1.0]));
        let h = Placeholder {
            reason: "no_model".into(),
            error: None,
            ring: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            z: [0.0, 0.5],
        };
        assert_eq!(h.edges().len(), 12);
        let geom = MeshGeom {
            triangles: Vec::new(),
            lo: [0.0; 3],
            hi: [1.0; 3],
        };
        let p = Part3d {
            reference: "b:U1".into(),
            designator: "U1".into(),
            bottom: false,
            dnp: false,
            models: vec![Instance {
                key: "k".into(),
                matrix: m,
            }],
            placeholder: Some(h),
        };
        assert_eq!(p.outline(|k| (k == "k").then_some(&geom)).len(), 24);
        // A model not yet held outlines nothing.
        assert_eq!(p.outline(|_| None).len(), 12);
    }
}
