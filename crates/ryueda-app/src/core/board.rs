//! A board's scene (`board.scene`, design 1035), kept by owner.
//!
//! The window holds owners by reference. An answer's owner sent whole
//! (with `layers`) replaces what the window held; one sent by `hash`
//! alone keeps the held owner, which must have that hash; one the answer
//! doesn't name is dropped. Points stay integer nanometres.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use serde_json::Value;

/// A ring of points, in nanometres.
pub type Ring = Vec<[i64; 2]>;

/// What one reference draws: a pad, track, via, zone or part.
#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub reference: String,
    pub kind: String,
    pub net: Option<String>,
    pub bbox: [i64; 4],
    pub hash: String,
    /// Layer to polygons, each its outer ring then its holes.
    pub layers: Arc<BTreeMap<String, Vec<Vec<Ring>>>>,
}

/// A layer the board draws, with its side and `board render`'s ink.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub side: String,
    pub colour: [u8; 3],
    pub alpha: u8,
    pub cut: bool,
}

/// A DRC finding, placed where its references are.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub id: String,
    pub code: String,
    pub severity: String,
    pub message: String,
    pub refs: Vec<String>,
    pub at: Option<[i64; 2]>,
    pub waived: bool,
}

/// One ratsnest line: the nearest points of two islands of a net.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub net: String,
    pub a: [i64; 2],
    pub b: [i64; 2],
}

/// The side a board is seen from: from below, x is mirrored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Top,
    Bottom,
}

/// A board as the window holds it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Board {
    pub id: String,
    pub name: String,
    pub revision: String,
    pub commit: Option<String>,
    pub background: [u8; 3],
    pub copper: Vec<String>,
    /// The bounds of every owner that draws; all zero when none does.
    pub bbox: [i64; 4],
    pub layers: Vec<Layer>,
    pub owners: BTreeMap<String, Owner>,
    pub ratsnest: Vec<Link>,
    pub findings: Vec<Finding>,
    pub unplaced: Vec<String>,
}

impl Board {
    /// A board from a whole answer (no `have`).
    pub fn from_json(v: &Value) -> Result<Board, String> {
        Board::default().merged(v)
    }

    /// This board moved on by `v`: owners sent whole replace the held
    /// ones, owners sent by hash keep them, the rest go. A hash the
    /// window doesn't hold is an error: ask again without `have`.
    pub fn merged(&self, v: &Value) -> Result<Board, String> {
        let mut owners = BTreeMap::new();
        for o in v["owners"].as_array().ok_or("no owners")? {
            let r = o["ref"].as_str().ok_or("an owner without ref")?.to_string();
            let hash = o["hash"]
                .as_str()
                .ok_or_else(|| format!("{r}: no hash"))?
                .to_string();
            let owner = if o.get("layers").is_some() {
                parse_owner(&r, &hash, o)?
            } else {
                match self.owners.get(&r) {
                    Some(h) if h.hash == hash => h.clone(),
                    _ => return Err(format!("{r}: hash {hash} isn't held")),
                }
            };
            owners.insert(r, owner);
        }
        Ok(Board {
            id: str_of(v, "id"),
            name: str_of(v, "name"),
            revision: str_of(v, "revision"),
            commit: v["commit"].as_str().map(str::to_string),
            background: rgb(&v["background"]),
            copper: strings(&v["copper"]),
            bbox: quad(&v["bbox"]),
            layers: each(&v["layers"], parse_layer),
            owners,
            ratsnest: each(&v["ratsnest"], parse_link),
            findings: each(&v["findings"], parse_finding),
            unplaced: strings(&v["unplaced"]),
        })
    }

    /// The hashes the window holds, for `have`.
    pub fn have(&self) -> Vec<String> {
        self.owners.values().map(|o| o.hash.clone()).collect()
    }
}

fn parse_owner(reference: &str, hash: &str, o: &Value) -> Result<Owner, String> {
    let mut layers = BTreeMap::new();
    for (name, polys) in o["layers"]
        .as_object()
        .ok_or_else(|| format!("{reference}: layers isn't an object"))?
    {
        let polys = polys
            .as_array()
            .ok_or_else(|| format!("{reference}: {name} isn't a list"))?
            .iter()
            .map(|p| polygon(p).ok_or_else(|| format!("{reference}: a bad polygon on {name}")))
            .collect::<Result<Vec<_>, _>>()?;
        layers.insert(name.clone(), polys);
    }
    Ok(Owner {
        reference: reference.to_string(),
        kind: str_of(o, "kind"),
        net: o["net"].as_str().map(str::to_string),
        bbox: quad(&o["bbox"]),
        hash: hash.to_string(),
        layers: Arc::new(layers),
    })
}

/// A polygon: its rings, the outer first.
fn polygon(v: &Value) -> Option<Vec<Ring>> {
    v.as_array()?
        .iter()
        .map(|r| r.as_array()?.iter().map(point).collect())
        .collect()
}

fn point(v: &Value) -> Option<[i64; 2]> {
    Some([v.get(0)?.as_i64()?, v.get(1)?.as_i64()?])
}

fn parse_layer(v: &Value) -> Layer {
    Layer {
        name: str_of(v, "name"),
        side: v["side"].as_str().unwrap_or("both").to_string(),
        colour: rgb(&v["colour"]),
        alpha: v["alpha"]
            .as_u64()
            .map_or(255, |a| u8::try_from(a).unwrap_or(255)),
        cut: v["cut"].as_bool().unwrap_or(false),
    }
}

/// A ratsnest line from `board check`'s connection (`a_at`, `b_at`).
fn parse_link(v: &Value) -> Link {
    Link {
        net: str_of(v, "net"),
        a: point(&v["a_at"]).unwrap_or_default(),
        b: point(&v["b_at"]).unwrap_or_default(),
    }
}

fn parse_finding(v: &Value) -> Finding {
    Finding {
        id: str_of(v, "id"),
        code: str_of(v, "code"),
        severity: str_of(v, "severity"),
        message: str_of(v, "message"),
        refs: strings(&v["refs"]),
        at: point(&v["at"]),
        waived: v["waived"].as_bool().unwrap_or(false),
    }
}

fn each<T>(v: &Value, f: fn(&Value) -> T) -> Vec<T> {
    v.as_array()
        .map(|a| a.iter().map(f).collect())
        .unwrap_or_default()
}

fn str_of(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

fn rgb(v: &Value) -> [u8; 3] {
    let c = |i: usize| {
        v.get(i)
            .and_then(Value::as_u64)
            .map_or(0, |x| u8::try_from(x).unwrap_or(255))
    };
    [c(0), c(1), c(2)]
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// `[x0, y0, x1, y1]`; zeros when null.
fn quad(v: &Value) -> [i64; 4] {
    let c = |i: usize| v.get(i).and_then(Value::as_i64).unwrap_or(0);
    [c(0), c(1), c(2), c(3)]
}

/// A board's fans for the GPU (stencil and cover): per layer, triangles
/// of `[x, y]` in mm from the bbox's centre, and where each owner's lie.
///
/// Every ring of a polygon fans from one anchor, the polygon's first
/// outer point, so under the even-odd rule a point is covered an odd
/// number of times exactly when it is inside the polygon.
#[derive(Clone, Debug, Default)]
pub struct Cut {
    pub revision: String,
    /// The bbox's centre, in nanometres.
    pub centre: [i64; 2],
    pub layers: BTreeMap<String, Fans>,
}

/// One layer's fan triangles, three vertices each, and each owner's range
/// of vertices.
#[derive(Clone, Debug, Default)]
pub struct Fans {
    pub vertices: Vec<[f32; 2]>,
    pub owners: BTreeMap<String, Range<usize>>,
}

impl Fans {
    /// The number of vertices.
    pub fn len(&self) -> usize {
        self.vertices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    pub fn triangles(&self) -> impl Iterator<Item = [[f32; 2]; 3]> + '_ {
        self.vertices.as_chunks::<3>().0.iter().copied()
    }
}

impl Cut {
    pub fn of(b: &Board) -> Cut {
        let centre = [(b.bbox[0] + b.bbox[2]) / 2, (b.bbox[1] + b.bbox[3]) / 2];
        let mm = |p: [i64; 2]| {
            [
                ((p[0] - centre[0]) as f64 / 1e6) as f32,
                ((p[1] - centre[1]) as f64 / 1e6) as f32,
            ]
        };
        let mut layers: BTreeMap<String, Fans> = BTreeMap::new();
        for o in b.owners.values() {
            for (l, polys) in o.layers.iter() {
                let f = layers.entry(l.clone()).or_default();
                let start = f.vertices.len();
                for poly in polys {
                    let Some(anchor) = poly.first().and_then(|r| r.first()).copied() else {
                        continue;
                    };
                    let a = mm(anchor);
                    for ring in poly {
                        // Rings are closed implicitly; the edges at the
                        // anchor give degenerate triangles, which draw
                        // nothing.
                        for i in 0..ring.len() {
                            let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
                            f.vertices.extend([a, mm(p), mm(q)]);
                        }
                    }
                }
                f.owners
                    .insert(o.reference.clone(), start..f.vertices.len());
            }
        }
        Cut {
            revision: b.revision.clone(),
            centre,
            layers,
        }
    }

    pub fn layer(&self, l: &str) -> Option<&Fans> {
        self.layers.get(l)
    }

    /// The vertices one owner draws on a layer.
    pub fn range(&self, l: &str, owner: &str) -> Option<Range<usize>> {
        self.layers.get(l)?.owners.get(owner).cloned()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(name: &str) -> Value {
        assert_eq!(name, "full");
        let square = json!([[[0, 0], [1000, 0], [1000, 1000], [0, 1000]]]);
        json!({
            "schema": 1, "board": "board/b", "id": "b", "name": "b", "revision": "r1",
            "background": [16, 20, 24], "copper": ["copper.top", "copper.bottom"],
            "bbox": [0, 0, 5000, 5000],
            "layers": [
                {"name": "copper.top", "side": "top", "colour": [200, 120, 40], "alpha": 200},
                {"name": "drill", "side": "both", "colour": [16, 20, 24], "alpha": 255, "cut": true}
            ],
            "owners": [
                {"ref": "b:R1", "kind": "part", "net": null, "bbox": [0, 0, 1000, 1000],
                 "hash": "h1", "layers": {"silk.top": [square]}},
                {"ref": "b:track/t2", "kind": "track", "net": "gnd", "bbox": [0, 0, 1000, 1000],
                 "hash": "h2", "layers": {"copper.top": [square]}},
                {"ref": "b:via/v1", "kind": "via", "net": "gnd", "bbox": [4000, 4000, 5000, 5000],
                 "hash": "h3", "layers": {"copper.top": [[[[4000, 4000], [5000, 4000], [5000, 5000]],
                                                        [[4400, 4400], [4600, 4400], [4600, 4600]]]],
                                         "drill": [square]}}
            ],
            "ratsnest": [{"net": "gnd", "a": "b:R1.1", "a_at": [1, 2], "b": "b:via/v1", "b_at": [3, 4],
                          "distance_nm": 3}],
            "findings": [{"id": "f1", "code": "board_clearance", "severity": "error",
                          "refs": ["b:track/t2", "b:via/v1"], "message": "too close",
                          "at": [500, 600], "waived": false}],
            "unplaced": ["b:C1"], "errors": 1, "warnings": 0
        })
    }

    #[test]
    fn a_whole_answer_is_read() {
        let b = Board::from_json(&fixture("full")).unwrap();
        assert_eq!(b.revision, "r1");
        assert_eq!(b.background, [16, 20, 24]);
        assert_eq!(b.bbox, [0, 0, 5000, 5000]);
        assert_eq!(b.layers.len(), 2);
        assert!(b.layers[1].cut && !b.layers[0].cut);
        assert_eq!(b.layers[0].alpha, 200);
        let via = &b.owners["b:via/v1"];
        assert_eq!(via.kind, "via");
        assert_eq!(via.net.as_deref(), Some("gnd"));
        assert_eq!(via.layers["copper.top"][0].len(), 2, "outer and one hole");
        assert_eq!(b.owners["b:R1"].net, None);
        assert_eq!(b.ratsnest[0].a, [1, 2]);
        assert_eq!(b.ratsnest[0].b, [3, 4]);
        assert_eq!(b.findings[0].at, Some([500, 600]));
        assert_eq!(b.unplaced, ["b:C1"]);
        assert_eq!(b.have(), ["h1", "h2", "h3"]);
    }

    #[test]
    fn a_lean_answer_keeps_the_owners_the_window_has() {
        let full = Board::from_json(&fixture("full")).unwrap();
        assert_eq!(full.owners.len(), 3);
        let lean = json!({
            "id": "b", "name": "b", "revision": "r2", "background": [16,20,24], "copper": ["copper.top","copper.bottom"],
            "bbox": [0,0,10,10], "layers": [], "ratsnest": [], "findings": [], "unplaced": [], "errors": 0, "warnings": 0,
            "owners": [{"ref": "b:R1", "hash": "h1"}, {"ref": "b:track/t2", "kind": "track", "net": "gnd",
                        "bbox": [0,0,1,1], "hash": "h9", "layers": {"copper.top": [[[[0,0],[1,0],[1,1]]]]}}]
        });
        let next = full.merged(&lean).unwrap();
        assert_eq!(next.owners.len(), 2, "b:via/v1 dropped");
        assert_eq!(next.owners["b:R1"], full.owners["b:R1"]);
        assert_eq!(next.owners["b:track/t2"].hash, "h9");
        assert!(
            full.merged(&json!({"owners": [{"ref": "b:R1", "hash": "other"}]}))
                .is_err(),
            "a hash the window doesn't hold is a fault: ask again whole"
        );
    }

    #[test]
    fn an_answer_without_ref_or_hash_is_refused() {
        assert!(Board::from_json(&json!({"owners": [{"hash": "h"}]})).is_err());
        assert!(Board::from_json(&json!({"owners": [{"ref": "b:R1", "layers": {}}]})).is_err());
        assert!(Board::from_json(&json!({})).is_err());
        let empty = Board::from_json(&json!({"owners": [], "bbox": null})).unwrap();
        assert_eq!(empty.bbox, [0, 0, 0, 0]);
    }

    fn owner(reference: &str, layer: &str, polys: Vec<Vec<Ring>>) -> Owner {
        Owner {
            reference: reference.into(),
            kind: "zone".into(),
            net: None,
            bbox: [0; 4],
            hash: "h".into(),
            layers: Arc::new([(layer.to_string(), polys)].into()),
        }
    }

    /// A 10 mm square with a 4 mm hole in its middle, the same on
    /// `copper.top` (orange) and `copper.bottom` (blue), on `board
    /// render`'s background: the GPU pass's fixture.
    pub(crate) fn square_with_hole_on_two_layers() -> Board {
        let sq = |a: i64, b: i64| vec![[a, a], [b, a], [b, b], [a, b]];
        let mut hole = sq(4_000_000, 6_000_000);
        hole.reverse();
        let ring = vec![vec![sq(0, 10_000_000), hole]];
        let o = Owner {
            reference: "b:pour/p".into(),
            kind: "pour".into(),
            net: Some("gnd".into()),
            bbox: [0, 0, 10_000_000, 10_000_000],
            hash: "h".into(),
            layers: Arc::new(
                [
                    ("copper.top".to_string(), ring.clone()),
                    ("copper.bottom".to_string(), ring),
                ]
                .into(),
            ),
        };
        let layer = |name: &str, side: &str, colour, alpha| Layer {
            name: name.into(),
            side: side.into(),
            colour,
            alpha,
            cut: false,
        };
        Board {
            id: "b".into(),
            name: "b".into(),
            revision: "r1".into(),
            background: [16, 20, 24],
            copper: vec!["copper.top".into(), "copper.bottom".into()],
            bbox: [0, 0, 10_000_000, 10_000_000],
            layers: vec![
                layer("copper.top", "top", [200, 130, 50], 230),
                layer("copper.bottom", "bottom", [70, 130, 210], 230),
            ],
            owners: [(o.reference.clone(), o)].into(),
            ..Default::default()
        }
    }

    /// Strictly inside a triangle of either winding.
    fn inside_tri(t: [[f32; 2]; 3], p: [f32; 2]) -> bool {
        let side = |a: [f32; 2], b: [f32; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
        s.iter().all(|v| *v > 0.0) || s.iter().all(|v| *v < 0.0)
    }

    #[test]
    fn a_square_with_a_hole_fans_to_an_odd_cover_inside_only() {
        let sq = |a: i64, b: i64| vec![[a, a], [b, a], [b, b], [a, b]];
        let mut hole = sq(4_000_000, 6_000_000);
        hole.reverse();
        let o = owner(
            "b:pour/p",
            "copper.top",
            vec![vec![sq(0, 10_000_000), hole]],
        );
        let board = Board {
            bbox: [0, 0, 10_000_000, 10_000_000],
            owners: [(o.reference.clone(), o)].into(),
            ..Default::default()
        };
        let cut = Cut::of(&board);
        let tris = cut.layer("copper.top").unwrap();
        let covers = |x: f32, y: f32| tris.triangles().filter(|t| inside_tri(*t, [x, y])).count();
        // Off the rays from the anchor (-5, -5) through the rings' points,
        // which are the fans' own edges.
        for (x, y) in [(-3.0, -1.0), (-1.0, -3.0), (4.0, 2.5), (2.5, 4.5)] {
            assert_eq!(covers(x, y) % 2, 1, "inside the ring at ({x}, {y})");
        }
        for (x, y) in [(0.5, -0.5), (-0.5, 0.7), (0.9, 0.2)] {
            assert_eq!(covers(x, y) % 2, 0, "inside the hole at ({x}, {y})");
        }
        for (x, y) in [(9.0, 8.0), (-6.0, 0.5), (5.5, -2.0)] {
            assert_eq!(covers(x, y) % 2, 0, "outside at ({x}, {y})");
        }
        assert_eq!(cut.range("copper.top", "b:pour/p"), Some(0..tris.len()));
    }
}
