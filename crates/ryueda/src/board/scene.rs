//! A board as the window draws it (design 1035): each owner's polygons
//! per layer, in integer nanometres, y up, flattened at the fill's bound.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use rayon::prelude::*;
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
