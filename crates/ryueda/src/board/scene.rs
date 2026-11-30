//! A board as the window draws it (design 1035): each owner's polygons
//! per layer, in integer nanometres, y up, flattened at the fill's bound.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use rayon::prelude::*;
use ryu_board::geom::Point as PPoint;
use ryu_board::render::Ink;
use ryu_board::shape::Shape;
use ryu_copper::poly::{FlattenOptions, Polygon};
use serde_json::{Value, json};

use super::shapes::BoardShapes;

/// Points within this many nanometres of the exact shapes.
pub const BOUND: i64 = ryu_copper::fill::BOUND;

/// One thing a person can pick, and what it draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    /// As findings name it: `<board>:R1`, `<board>:R1/1`,
    /// `<board>:track/<id>`, `:via/`, `:hole/`, `:pour/<id>`,
    /// `:drawing/`, `:keepout/`, `<board>:outline`.
    pub reference: String,
    /// `part`, `pad`, `track`, `via`, `hole`, `pour`, `drawing`,
    /// `keepout`, `outline`.
    pub kind: &'static str,
    pub net: Option<String>,
    /// Layer name to its polygons; outer rings counter-clockwise, holes
    /// clockwise, each ring starting at its least point.
    pub layers: BTreeMap<String, Arc<Vec<Polygon>>>,
    /// `[x0, y0, x1, y1]` over every point; `[MAX, MAX, MIN, MIN]` when
    /// it draws nothing.
    pub bbox: [i64; 4],
    /// 32 hex of BLAKE3 over `ryueda.board-owner.1`, the reference, the
    /// kind, the net and each layer's rings.
    pub hash: String,
}

/// Flattened polygons by shape, so a shape seen before isn't flattened
/// again (the session keeps one per board).
#[derive(Default)]
pub struct Flattened {
    pub by: HashMap<Shape, Arc<Vec<Polygon>>>,
}

impl Flattened {
    /// `s` flattened within [`BOUND`] and merged into simple polygons.
    pub fn get(&mut self, s: &Shape) -> Arc<Vec<Polygon>> {
        if let Some(p) = self.by.get(s) {
            return p.clone();
        }
        let p = flatten(s);
        self.by.insert(s.clone(), p.clone());
        p
    }
}

/// `s` flattened within [`BOUND`] and merged into simple polygons.
fn flatten(s: &Shape) -> Arc<Vec<Polygon>> {
    let parts = ryu_copper::poly::flatten_shape(s, &FlattenOptions::new(BOUND));
    Arc::new(ryu_copper::poly::merge_layer(&parts, &[]).polygons)
}

/// An owner's kind, from its reference.
pub fn kind_of(reference: &str) -> &'static str {
    let rest = reference.split_once(':').map_or(reference, |(_, r)| r);
    for k in ["track", "via", "hole", "pour", "drawing", "keepout"] {
        if rest.strip_prefix(k).is_some_and(|r| r.starts_with('/')) {
            return k;
        }
    }
    if rest == "outline" {
        "outline"
    } else if rest.contains('/') {
        "pad"
    } else {
        "part"
    }
}

type Gathered = BTreeMap<String, (Option<String>, BTreeMap<String, Vec<Polygon>>)>;

/// One shape an owner draws on a layer.
struct Put<'a> {
    owner: Cow<'a, str>,
    net: Option<&'a str>,
    layer: Cow<'a, str>,
    shape: Cow<'a, Shape>,
}

/// Every owner of `s`, sorted by reference.
pub fn owners(s: &BoardShapes, f: &mut Flattened) -> Vec<Owner> {
    owners_with(s, f, &mut Flattened::default())
}

/// [`owners`], each shape's polygons taken from `from` when it has them,
/// else flattened (in parallel) and put there; every shape the owners
/// draw is put in `used` too, so a caller keeping only `used` keeps
/// only this board's shapes.
pub fn owners_with(s: &BoardShapes, from: &mut Flattened, used: &mut Flattened) -> Vec<Owner> {
    let nets = super::scene_nets(s);
    let puts = puts(s, &nets);
    // The shapes `from` lacks, each once, in the order first drawn: each
    // one's polygons depend only on the shape, so the thread count can't
    // move them.
    let mut seen: HashSet<&Shape> = HashSet::new();
    let missing: Vec<&Shape> = puts
        .iter()
        .map(|p| p.shape.as_ref())
        .filter(|sh| !from.by.contains_key(*sh) && seen.insert(*sh))
        .collect();
    let flat: Vec<Arc<Vec<Polygon>>> = missing.par_iter().map(|sh| flatten(sh)).collect();
    for (sh, p) in missing.into_iter().zip(flat) {
        from.by.insert(sh.clone(), p);
    }
    let mut by: Gathered = BTreeMap::new();
    for p in &puts {
        let polys = &from.by[p.shape.as_ref()];
        if !used.by.contains_key(p.shape.as_ref()) {
            used.by.insert(p.shape.as_ref().clone(), polys.clone());
        }
        let e = by.entry(strip_sub(&p.owner).to_string()).or_default();
        if e.0.is_none() {
            e.0 = p.net.map(str::to_string);
        }
        e.1.entry(p.layer.clone().into_owned())
            .or_default()
            .extend(polys.iter().cloned());
    }
    by.into_iter()
        .map(|(reference, (net, layers))| owner(reference, net, layers))
        .collect()
}

/// What each owner of `s` draws, in drawing order.
fn puts<'a>(s: &'a BoardShapes, nets: &'a HashMap<String, String>) -> Vec<Put<'a>> {
    let mut out = Vec::new();
    let n = s.n();
    let names = super::stackup::names(n);
    // Each pad's copper and mask, by its part's owner: the part's own
    // entries of them are the pad's to draw.
    let mut of_pads: HashSet<(&str, &str, &Shape)> = HashSet::new();
    for pad in &s.pads {
        let part = pad.reference.rsplit_once('/').map_or("", |(a, _)| a);
        for (l, name) in names.iter().enumerate() {
            if pad.on(l, n) {
                of_pads.insert((part, name, &pad.copper));
            }
        }
        for (m, l) in pad.mask.iter().zip(["mask.top", "mask.bottom"]) {
            if let Some(m) = m {
                of_pads.insert((part, l, m));
            }
        }
    }
    for (layer, list) in &s.layers {
        for (owner, shape) in list {
            if of_pads.contains(&(owner.as_str(), layer.as_str(), shape)) {
                continue;
            }
            out.push(Put {
                owner: Cow::Borrowed(owner),
                net: nets.get(owner).map(String::as_str),
                layer: Cow::Borrowed(layer),
                shape: Cow::Borrowed(shape),
            });
        }
    }
    for pad in &s.pads {
        let net = pad.net.as_deref();
        for (l, name) in names.iter().enumerate() {
            if pad.on(l, n) {
                out.push(Put {
                    owner: Cow::Borrowed(&pad.reference),
                    net,
                    layer: Cow::Owned(name.clone()),
                    shape: Cow::Borrowed(&pad.copper),
                });
            }
        }
        for (m, l) in pad.mask.iter().zip(["mask.top", "mask.bottom"]) {
            if let Some(m) = m {
                out.push(Put {
                    owner: Cow::Borrowed(&pad.reference),
                    net,
                    layer: Cow::Borrowed(l),
                    shape: Cow::Borrowed(m),
                });
            }
        }
    }
    for h in &s.holes {
        out.push(Put {
            owner: Cow::Borrowed(&h.owner),
            net: nets.get(&h.owner).map(String::as_str),
            layer: Cow::Borrowed("drill"),
            shape: Cow::Owned(super::render::hole_shape(&h.shape)),
        });
    }
    for k in &s.keepouts {
        out.push(Put {
            owner: Cow::Borrowed(&k.reference),
            net: None,
            layer: Cow::Borrowed("keepout"),
            shape: Cow::Borrowed(&k.shape),
        });
    }
    out.push(Put {
        owner: Cow::Owned(format!("{}:outline", s.id)),
        net: None,
        layer: Cow::Borrowed("outline"),
        shape: Cow::Borrowed(&s.outline),
    });
    out
}

/// `a#hole` and `a#keepout/k` are drawn as `a`'s.
fn strip_sub(r: &str) -> &str {
    r.split_once('#').map_or(r, |(a, _)| a)
}

/// One length-prefixed piece of a hash's input.
fn piece(h: &mut blake3::Hasher, b: &[u8]) {
    h.update(&(b.len() as u64).to_le_bytes());
    h.update(b);
}

fn owner(reference: String, net: Option<String>, layers: BTreeMap<String, Vec<Polygon>>) -> Owner {
    let mut h = blake3::Hasher::new();
    piece(&mut h, b"ryueda.board-owner.1");
    piece(&mut h, reference.as_bytes());
    let kind = kind_of(&reference);
    piece(&mut h, kind.as_bytes());
    piece(&mut h, net.as_deref().unwrap_or("").as_bytes());
    let mut bbox = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    let mut out = BTreeMap::new();
    for (l, mut polys) in layers {
        polys.sort();
        piece(&mut h, l.as_bytes());
        h.update(&(polys.len() as u64).to_le_bytes());
        for p in &polys {
            h.update(&(p.holes.len() as u64).to_le_bytes());
            for ring in std::iter::once(&p.outer).chain(&p.holes) {
                h.update(&(ring.len() as u64).to_le_bytes());
                for q in ring {
                    h.update(&q.x.to_le_bytes());
                    h.update(&q.y.to_le_bytes());
                    bbox = [
                        bbox[0].min(q.x),
                        bbox[1].min(q.y),
                        bbox[2].max(q.x),
                        bbox[3].max(q.y),
                    ];
                }
            }
        }
        out.insert(l, Arc::new(polys));
    }
    let hash = h.finalize().to_hex()[..32].to_string();
    Owner {
        reference,
        kind,
        net,
        layers: out,
        bbox,
        hash,
    }
}

/// What the window asks of a board's scene.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// Only these layers, in each owner and in the layer list; every
    /// layer when empty.
    pub layers: Vec<String>,
    /// The owners' hashes the window already has: those owners are sent
    /// as their reference and hash alone.
    pub have: Vec<String>,
}

/// `board.scene`: the board's owners and their polygons from the working
/// files, its layers with `board render`'s inks, the ratsnest, the
/// findings and the unplaced parts, every length in nanometres.
pub fn answer(
    session: &mut crate::session::Session,
    board: &crate::id::Id,
    ask: &Ask,
) -> crate::error::Result<Value> {
    let check = session.board_check(board)?;
    let owners = session.board_scene_owners(board)?;
    let revision = session.project().boards[board].revision.clone();
    Ok(assemble(board, &check, &owners, ask, revision))
}

/// [`answer`] from a check and its owners.
pub(crate) fn assemble(
    board: &crate::id::Id,
    c: &super::drc::BoardCheck,
    owners: &[Owner],
    ask: &Ask,
    revision: String,
) -> Value {
    let s = &c.shapes;
    let have: HashSet<&str> = ask.have.iter().map(String::as_str).collect();
    let keep = |l: &str| ask.layers.is_empty() || ask.layers.iter().any(|k| k == l);
    let kept: Vec<&Owner> = owners
        .iter()
        .filter(|o| o.layers.keys().any(|l| keep(l)))
        .collect();
    let sent: Vec<Value> = kept
        .iter()
        .map(|o| {
            if have.contains(o.hash.as_str()) {
                return json!({"ref": o.reference, "hash": o.hash});
            }
            let layers: serde_json::Map<String, Value> = o
                .layers
                .iter()
                .filter(|(l, _)| keep(l))
                .map(|(l, ps)| (l.clone(), Value::Array(ps.iter().map(poly_json).collect())))
                .collect();
            json!({
                "ref": o.reference,
                "kind": o.kind,
                "net": o.net,
                "bbox": o.bbox,
                "hash": o.hash,
                "layers": layers,
            })
        })
        .collect();
    let layers: Vec<Value> = layer_list(s)
        .into_iter()
        .filter(|l| keep(l))
        .map(|l| layer_json(&l))
        .collect();
    let findings: Vec<Value> = c
        .findings
        .iter()
        .map(|f| {
            let at = super::cmd::place_of(s, &f.refs).map(|p| json!([p.x, p.y]));
            json!({
                "id": f.id,
                "code": f.code,
                "severity": f.severity,
                "refs": f.refs,
                "message": f.message,
                "at": at,
                "waived": f.waived.is_some(),
            })
        })
        .collect();
    json!({
        "schema": crate::OUTPUT_SCHEMA,
        "board": format!("board/{board}"),
        "id": board.to_string(),
        "name": s.name,
        "revision": revision,
        "background": super::render::BACKGROUND,
        "copper": super::stackup::names(s.n()),
        "bbox": owners_bbox(&kept),
        "layers": layers,
        "owners": sent,
        "ratsnest": super::cmd::connections(c),
        "findings": findings,
        "unplaced": super::cmd::unplaced_refs(c),
        "errors": c.errors(),
        "warnings": c.warnings(),
    })
}

/// Every layer `board render` knows on this board, then any other a
/// drawing is on, in `board render`'s order.
fn layer_list(s: &BoardShapes) -> Vec<String> {
    let mut out = super::render::layers(s.n());
    for l in s.layers.keys() {
        if !out.contains(l) {
            out.push(l.clone());
        }
    }
    out
}

/// A layer's name, side and ink.
fn layer_json(l: &str) -> Value {
    let side = if l.ends_with(".top") {
        "top"
    } else if l.ends_with(".bottom") {
        "bottom"
    } else {
        "both"
    };
    match super::render::ink(l) {
        Ink::Paint { colour, alpha } => {
            json!({"name": l, "side": side, "colour": colour, "alpha": alpha})
        }
        Ink::Cut => json!({
            "name": l,
            "side": side,
            "colour": super::render::BACKGROUND,
            "alpha": 255,
            "cut": true,
        }),
    }
}

/// The bounds of every owner that draws something; null when none does.
fn owners_bbox(owners: &[&Owner]) -> Value {
    let b =
        owners
            .iter()
            .filter(|o| o.bbox[0] <= o.bbox[2])
            .fold(None, |b: Option<[i64; 4]>, o| {
                Some(b.map_or(o.bbox, |b| {
                    [
                        b[0].min(o.bbox[0]),
                        b[1].min(o.bbox[1]),
                        b[2].max(o.bbox[2]),
                        b[3].max(o.bbox[3]),
                    ]
                }))
            });
    json!(b)
}

/// A polygon as rings of `[x, y]`, the outer first.
fn poly_json(p: &Polygon) -> Value {
    let ring = |r: &Vec<PPoint>| Value::Array(r.iter().map(|q| json!([q.x, q.y])).collect());
    Value::Array(
        std::iter::once(&p.outer)
            .chain(&p.holes)
            .map(ring)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owners_of(
        f: fn() -> (
            tempfile::TempDir,
            crate::project::Project,
            crate::board::load::BoardFiles,
        ),
    ) -> Vec<Owner> {
        let (_d, p, b) = f();
        let s = crate::board::shapes::build(&p, &b).unwrap();
        owners(&s, &mut Flattened::default())
    }

    #[test]
    fn a_boards_owners_are_its_parts_pads_tracks_vias_and_pours() {
        let sc = owners_of(crate::board::shapes::tests::via_in_pour);
        let kinds: Vec<_> = sc.iter().map(|o| (o.kind, o.reference.as_str())).collect();
        assert!(
            kinds
                .iter()
                .any(|(k, r)| *k == "via" && r.contains(":via/"))
        );
        assert!(kinds.iter().any(|(k, _)| *k == "pour"));
        assert!(kinds.iter().any(|(k, _)| *k == "outline"));
        // Sorted by reference, each once.
        let refs: Vec<_> = sc.iter().map(|o| o.reference.clone()).collect();
        let mut sorted = refs.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(refs, sorted);
        // Rings: outer counter-clockwise.
        for o in &sc {
            for polys in o.layers.values() {
                for p in polys.iter() {
                    let p: &Polygon = p;
                    assert!(area2(&p.outer) > 0, "{} outer ring is ccw", o.reference);
                    for h in &p.holes {
                        assert!(area2(h) < 0);
                    }
                }
            }
        }
    }

    #[test]
    fn an_owners_hash_moves_only_with_what_it_draws() {
        let a = owners_of(crate::board::shapes::tests::via_in_pour);
        let again = owners_of(crate::board::shapes::tests::via_in_pour);
        assert_eq!(a, again);
        // The via a millimetre right.
        let c = owners_of(crate::board::shapes::tests::via_in_pour_moved);
        let h = |v: &[Owner], k| v.iter().find(|o| o.kind == k).unwrap().hash.clone();
        assert_ne!(h(&a, "via"), h(&c, "via"));
        assert_eq!(h(&a, "outline"), h(&c, "outline"));
    }

    #[test]
    fn pads_draw_their_copper_and_the_part_the_rest() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let s = crate::board::shapes::build(&p, &p.boards[&id]).unwrap();
        let sc = owners(&s, &mut Flattened::default());
        let pads: Vec<_> = sc.iter().filter(|o| o.kind == "pad").collect();
        assert_eq!(pads.len(), s.pads.len());
        assert!(pads.iter().all(|o| o.layers.contains_key("copper.top")));
        for part in sc.iter().filter(|o| o.kind == "part") {
            assert!(
                !part.layers.keys().any(|l| l.starts_with("copper.")),
                "{} draws no pad's copper",
                part.reference
            );
        }
        assert!(sc.iter().any(|o| o.kind == "part"));
    }

    #[test]
    fn the_answer_names_owners_by_hash_and_leaves_out_what_the_window_has() {
        let (_dir, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse(crate::board::shapes::tests::BOARD, "board").unwrap();
        let full = answer(&mut s, &b, &Ask::default()).unwrap();
        let owners = full["owners"].as_array().unwrap();
        assert!(owners.iter().all(|o| o["layers"].is_object()));
        let have: Vec<String> = owners
            .iter()
            .map(|o| o["hash"].as_str().unwrap().into())
            .collect();
        let lean = answer(
            &mut s,
            &b,
            &Ask {
                have: have.clone(),
                ..Ask::default()
            },
        )
        .unwrap();
        assert!(
            lean["owners"]
                .as_array()
                .unwrap()
                .iter()
                .all(|o| o.get("layers").is_none())
        );
        assert_eq!(lean["owners"].as_array().unwrap().len(), owners.len());
        let copper = answer(
            &mut s,
            &b,
            &Ask {
                layers: vec!["copper.top".into()],
                ..Ask::default()
            },
        )
        .unwrap();
        for o in copper["owners"].as_array().unwrap() {
            assert_eq!(
                o["layers"].as_object().unwrap().keys().collect::<Vec<_>>(),
                ["copper.top"]
            );
        }
        assert!(full["findings"].is_array() && full["ratsnest"].is_array());
    }

    fn area2(r: &[PPoint]) -> i128 {
        let n = r.len();
        (0..n)
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % n]);
                a.x as i128 * b.y as i128 - b.x as i128 * a.y as i128
            })
            .sum()
    }
}
