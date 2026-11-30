//! A board as the window draws it (design 1035): each owner's polygons
//! per layer, in integer nanometres, y up, flattened at the fill's bound.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use ryu_board::shape::Shape;
use ryu_copper::poly::{FlattenOptions, Polygon};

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
        let parts = ryu_copper::poly::flatten_shape(s, &FlattenOptions::new(BOUND));
        let merged = ryu_copper::poly::merge_layer(&parts, &[]);
        let p = Arc::new(merged.polygons);
        self.by.insert(s.clone(), p.clone());
        p
    }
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

/// Every owner of `s`, sorted by reference.
pub fn owners(s: &BoardShapes, f: &mut Flattened) -> Vec<Owner> {
    let mut by: Gathered = BTreeMap::new();
    let mut put = |r: &str, net: Option<&str>, layer: &str, shape: &Shape, f: &mut Flattened| {
        let e = by.entry(strip_sub(r).to_string()).or_default();
        if e.0.is_none() {
            e.0 = net.map(str::to_string);
        }
        e.1.entry(layer.to_string())
            .or_default()
            .extend(f.get(shape).iter().cloned());
    };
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
    let nets = super::scene_nets(s);
    for (layer, list) in &s.layers {
        for (owner, shape) in list {
            if of_pads.contains(&(owner.as_str(), layer.as_str(), shape)) {
                continue;
            }
            put(owner, nets.get(owner).map(String::as_str), layer, shape, f);
        }
    }
    for pad in &s.pads {
        for (l, name) in names.iter().enumerate() {
            if pad.on(l, n) {
                put(&pad.reference, pad.net.as_deref(), name, &pad.copper, f);
            }
        }
        for (m, l) in pad.mask.iter().zip(["mask.top", "mask.bottom"]) {
            if let Some(m) = m {
                put(&pad.reference, pad.net.as_deref(), l, m, f);
            }
        }
    }
    for h in &s.holes {
        let net = nets.get(&h.owner).map(String::as_str);
        put(
            &h.owner,
            net,
            "drill",
            &super::render::hole_shape(&h.shape),
            f,
        );
    }
    for k in &s.keepouts {
        put(&k.reference, None, "keepout", &k.shape, f);
    }
    let outline = format!("{}:outline", s.id);
    put(&outline, None, "outline", &s.outline, f);
    by.into_iter()
        .map(|(reference, (net, layers))| owner(reference, net, layers))
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as PPoint;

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
