//! A board as the window draws it (design 1035): each owner's polygons
//! per layer, in integer nanometres, y up, flattened at the fill's bound.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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
/// again (the session keeps one per board), and each owner as last
/// built, so one that draws the very same flattened shapes isn't
/// gathered and hashed again.
#[derive(Default)]
pub struct Flattened {
    /// By [`key`]: the shapes of that key and their polygons. Each
    /// shape's `Arc` is its own, so one is found again by pointer.
    by: HashMap<u64, Vec<Kept>>,
    /// How many scenes were built from these.
    scene: u64,
    /// Sorted by reference.
    built: Vec<(Drawn, Owner)>,
}

/// A shape kept flattened.
struct Kept {
    shape: Shape,
    flat: Flat,
    /// The last scene that drew it, by [`Flattened::scene`]: set while the
    /// shapes are looked up side by side.
    drawn: AtomicU64,
}

/// A shape's polygons, flattened.
type Flat = Arc<Vec<Polygon>>;

/// What an owner was built from: its net, and each layer's flattened
/// shapes in drawing order. The `Arc`s are held, so a pointer compared
/// is never one reused by another shape.
type Drawn = (Option<String>, Vec<(String, Vec<Arc<Vec<Polygon>>>)>);

/// An owner's reference and drawing, with its last build if it had one.
type Paired<'a> = (&'a str, Drawn, Option<(Drawn, Owner)>);

/// Whether `a` holds the very same flattened shapes as `b`, in order.
fn same(a: &Drawn, b: &Drawn) -> bool {
    a.0 == b.0
        && a.1.len() == b.1.len()
        && a.1.iter().zip(&b.1).all(|((la, xa), (lb, xb))| {
            la == lb && xa.len() == xb.len() && xa.iter().zip(xb).all(|(x, y)| Arc::ptr_eq(x, y))
        })
}

impl Flattened {
    /// `s` flattened within [`BOUND`] and merged into simple polygons.
    pub fn get(&mut self, s: &Shape) -> Arc<Vec<Polygon>> {
        let k = key(s);
        if let Some(p) = self.find(k, s) {
            return p.clone();
        }
        let p = flatten(s);
        self.keep(k, s.clone(), p.clone());
        p
    }

    /// How many shapes are kept.
    pub fn shapes(&self) -> usize {
        self.by.values().map(Vec::len).sum()
    }

    fn keep(&mut self, k: u64, shape: Shape, flat: Flat) {
        self.by.entry(k).or_default().push(Kept {
            shape,
            flat,
            drawn: AtomicU64::new(self.scene),
        });
    }

    /// `s`'s polygons, `k` being its [`key`].
    fn find(&self, k: u64, s: &Shape) -> Option<&Flat> {
        self.kept(k, s).map(|x| &x.flat)
    }

    fn kept(&self, k: u64, s: &Shape) -> Option<&Kept> {
        self.by.get(&k)?.iter().find(|x| x.shape == *s)
    }

    /// [`Flattened::find`], the shape marked as drawn by this scene.
    fn draw(&self, k: u64, s: &Shape) -> Option<&Flat> {
        let x = self.kept(k, s)?;
        // Many owners draw one shape: written once, so the threads don't
        // take its line from each other.
        if x.drawn.load(Ordering::Relaxed) != self.scene {
            x.drawn.store(self.scene, Ordering::Relaxed);
        }
        Some(&x.flat)
    }

    /// Drops every shape this scene didn't draw. The others stay where
    /// they are: moving each to a map of its own cost 23 ms a scene on the
    /// scale board (#2618).
    fn prune(&mut self) {
        let scene = self.scene;
        self.by.retain(|_, list| {
            list.retain_mut(|x| *x.drawn.get_mut() == scene);
            !list.is_empty()
        });
    }
}

/// A shape's key in [`Flattened`]: a fixed SipHash, worked out once per
/// shape drawn (in parallel), not once per look-up.
fn key(s: &Shape) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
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

/// Where a board reference is: the box over what it draws and the side
/// it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Located {
    /// `[x0, y0, x1, y1]`, nanometres.
    pub bbox: [i64; 4],
    /// `top` or `bottom`: `bottom` when what it draws is on bottom layers
    /// and no top one.
    pub side: &'static str,
}

/// The owner `reference` names (`<board>:U1/1`), or every owner under it
/// (`<board>:U1` with no owner of its own is its pads, `<board>:U1/1`'s
/// are under `<board>:U1/1/`): the box over what they draw and their
/// side. `<board>:net:<name>` (a net picked on the board) is every owner
/// claiming that net. `None` when nothing it names draws.
pub fn locate(owners: &[Owner], reference: &str) -> Option<Located> {
    let under = format!("{reference}/");
    let exact: Vec<&Owner> = owners.iter().filter(|o| o.reference == reference).collect();
    let found: Vec<&Owner> = if let Some(net) = net_of(reference) {
        owners
            .iter()
            .filter(|o| o.net.as_deref() == Some(net))
            .collect()
    } else if exact.is_empty() {
        owners
            .iter()
            .filter(|o| o.reference.starts_with(&under))
            .collect()
    } else {
        exact
    };
    let mut bbox = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    let (mut top, mut bottom) = (false, false);
    for o in &found {
        bbox = [
            bbox[0].min(o.bbox[0]),
            bbox[1].min(o.bbox[1]),
            bbox[2].max(o.bbox[2]),
            bbox[3].max(o.bbox[3]),
        ];
        for l in o.layers.keys() {
            top |= l.ends_with(".top");
            bottom |= l.ends_with(".bottom");
        }
    }
    if bbox[0] > bbox[2] || bbox[1] > bbox[3] {
        return None;
    }
    let side = if bottom && !top { "bottom" } else { "top" };
    Some(Located { bbox, side })
}

/// The net `<board>:net:<name>` names, as a net picked on the board is
/// selected.
fn net_of(reference: &str) -> Option<&str> {
    reference.split_once(':')?.1.strip_prefix("net:")
}

/// One shape an owner draws on a layer.
struct Put<'a> {
    owner: Cow<'a, str>,
    net: Option<&'a str>,
    layer: Cow<'a, str>,
    shape: Cow<'a, Shape>,
}

/// Every owner of `s`, sorted by reference, each shape's polygons taken
/// from `kept` when it has them, else flattened (in parallel). After it
/// `kept` holds the shapes these owners draw and no others, and each owner
/// as built; an owner drawing the very same flattened shapes as last time
/// is taken as built.
pub fn owners(s: &BoardShapes, kept: &mut Flattened) -> Vec<Owner> {
    let stage = crate::profile::stage("scene.nets");
    let nets = super::scene_nets(s);
    drop(stage);
    let stage = crate::profile::stage("scene.puts");
    let puts = puts(s, &nets);
    drop(stage);
    let stage = crate::profile::stage("scene.flatten");
    kept.scene += 1;
    let keys: Vec<u64> = puts.par_iter().map(|p| key(&p.shape)).collect();
    let found: Vec<Option<Arc<Vec<Polygon>>>> = puts
        .par_iter()
        .zip(&keys)
        .map(|(p, &k)| kept.draw(k, &p.shape).cloned())
        .collect();
    // The shapes `kept` lacks, each once, in the order first drawn: each
    // one's polygons depend only on the shape, so the thread count can't
    // move them.
    let mut firsts: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut missing: Vec<usize> = Vec::new();
    for (i, f) in found.iter().enumerate() {
        if f.is_none() {
            let e = firsts.entry(keys[i]).or_default();
            if !e.iter().any(|&j| puts[j].shape == puts[i].shape) {
                e.push(i);
                missing.push(i);
            }
        }
    }
    let flat: Vec<Arc<Vec<Polygon>>> = missing
        .par_iter()
        .map(|&i| flatten(&puts[i].shape))
        .collect();
    for (&i, p) in missing.iter().zip(flat) {
        kept.keep(keys[i], puts[i].shape.as_ref().clone(), p);
    }
    let polys: Vec<Arc<Vec<Polygon>>> = found
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            f.unwrap_or_else(|| {
                kept.find(keys[i], &puts[i].shape)
                    .expect("flattened above")
                    .clone()
            })
        })
        .collect();
    drop(stage);
    let stage = crate::profile::stage("scene.gather");
    kept.prune();
    drop(stage);
    let stage = crate::profile::stage("scene.drawn");
    // The puts by owner then layer, each layer's in drawing order (the
    // sort is stable).
    let mut order: Vec<usize> = (0..puts.len()).collect();
    order.par_sort_by(|&a, &b| {
        let (pa, pb) = (&puts[a], &puts[b]);
        strip_sub(&pa.owner)
            .cmp(strip_sub(&pb.owner))
            .then_with(|| pa.layer.cmp(&pb.layer))
    });
    // Each owner's run of `order`.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, &k) in order.iter().enumerate() {
        match runs.last_mut() {
            Some((a, end)) if strip_sub(&puts[order[*a]].owner) == strip_sub(&puts[k].owner) => {
                *end = i + 1
            }
            _ => runs.push((i, i + 1)),
        }
    }
    let drawn: Vec<(&str, Drawn)> = runs
        .par_iter()
        .map(|&(a, b)| {
            let run = &order[a..b];
            let r = strip_sub(&puts[run[0]].owner);
            // The first net in drawing order.
            let net = run
                .iter()
                .filter(|&&k| puts[k].net.is_some())
                .min()
                .and_then(|&k| puts[k].net)
                .map(str::to_string);
            let mut layers: Vec<(String, Vec<Arc<Vec<Polygon>>>)> = Vec::new();
            for &k in run {
                let l = puts[k].layer.as_ref();
                match layers.last_mut() {
                    Some((x, v)) if x == l => v.push(polys[k].clone()),
                    _ => layers.push((l.to_string(), vec![polys[k].clone()])),
                }
            }
            (r, (net, layers))
        })
        .collect();
    drop(stage);
    let stage = crate::profile::stage("scene.hash");
    // Each owner paired with its last build, both sorted by reference.
    let mut old = std::mem::take(&mut kept.built).into_iter().peekable();
    let paired: Vec<Paired> = drawn
        .into_iter()
        .map(|(r, d)| {
            while old.peek().is_some_and(|(_, o)| o.reference.as_str() < r) {
                old.next();
            }
            let was = old.next_if(|(_, o)| o.reference == r);
            (r, d, was)
        })
        .collect();
    drop(old);
    let out: Vec<(Drawn, Owner)> = paired
        .into_par_iter()
        .map(|(r, d, was)| match was {
            Some((w, o)) if same(&w, &d) => (d, o),
            _ => {
                let layers =
                    d.1.iter()
                        .map(|(l, x)| {
                            (
                                l.clone(),
                                x.iter().flat_map(|p| p.iter().cloned()).collect(),
                            )
                        })
                        .collect();
                let o = owner(r.to_string(), d.0.clone(), layers);
                (d, o)
            }
        })
        .collect();
    drop(stage);
    let _stage = crate::profile::stage("scene.keep");
    let owners = out.par_iter().map(|(_, o)| o.clone()).collect();
    kept.built = out;
    owners
}

/// What each owner of `s` draws, in drawing order.
fn puts<'a>(s: &'a BoardShapes, nets: &'a HashMap<String, String>) -> Vec<Put<'a>> {
    let mut out = Vec::new();
    let n = s.n();
    let names = super::stackup::names(n);
    // Each pad's copper and mask, by its part's owner: the part's own
    // entries of them are the pad's to draw.
    // By part and layer, so no shape is hashed: a part has few pads.
    let mut of_pads: HashMap<(&str, &str), Vec<&Shape>> = HashMap::new();
    for pad in &s.pads {
        let part = pad.reference.rsplit_once('/').map_or("", |(a, _)| a);
        for (l, name) in names.iter().enumerate() {
            // Its copper on this layer (ryueda 22.B: a stack's own, none
            // where it was left out), as `shapes::one` put it.
            if let Some(shape) = pad.copper_on(l, n) {
                of_pads.entry((part, name)).or_default().push(shape);
            }
        }
        for (m, l) in pad.mask.iter().zip(["mask.top", "mask.bottom"]) {
            if let Some(m) = m {
                of_pads.entry((part, l)).or_default().push(m);
            }
        }
    }
    // In parallel, in order.
    let entries: Vec<(&String, &(String, std::sync::Arc<Shape>))> = s
        .layers
        .iter()
        .flat_map(|(layer, list)| list.iter().map(move |e| (layer, e)))
        .collect();
    out.par_extend(
        entries
            .into_par_iter()
            .filter_map(|(layer, (owner, shape))| {
                if of_pads
                    .get(&(owner.as_str(), layer.as_str()))
                    .is_some_and(|x| x.contains(&&**shape))
                {
                    return None;
                }
                Some(Put {
                    owner: Cow::Borrowed(owner),
                    net: nets.get(owner).map(String::as_str),
                    layer: Cow::Borrowed(layer),
                    shape: Cow::Borrowed(shape),
                })
            }),
    );
    for pad in &s.pads {
        let net = pad.net.as_deref();
        for (l, name) in names.iter().enumerate() {
            if let Some(shape) = pad.copper_on(l, n) {
                out.push(Put {
                    owner: Cow::Borrowed(&pad.reference),
                    net,
                    layer: Cow::Owned(name.clone()),
                    shape: Cow::Borrowed(shape),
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
    // The outline's boundary, as `board render` draws it: its region
    // filled would cover every layer under it.
    out.push(Put {
        owner: Cow::Owned(format!("{}:outline", s.id)),
        net: None,
        layer: Cow::Borrowed("outline"),
        shape: Cow::Owned(super::render::outline_drawn(s)),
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

/// How an answer carries the owners' polygons.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Planes {
    /// As JSON, in each owner's `layers` (the CLI's and agents').
    #[default]
    Json,
    /// As [`PLANES`] bytes after the answer; each owner's `layers` names
    /// its layers in the bytes' order (the window's).
    Binary,
    /// Not at all: each owner's `layers` names its layers, as with
    /// [`Planes::Binary`], and no bytes follow (ryupdm 9.A: what the
    /// hosted service's picker reads).
    None,
}

impl Planes {
    pub fn is_json(&self) -> bool {
        *self == Planes::Json
    }
}

/// The encoding of [`Planes::Binary`]'s bytes: per owner sent whole, in
/// the answer's order, per layer it names, in that order, a varint
/// polygon count; per polygon a varint ring count (the outer first);
/// per ring a varint point count, then each point's x and y in
/// nanometres as zigzag varints, from `(0, 0)` for a ring's first point
/// and from the point before after that.
pub const PLANES: &str = "ryueda.board-planes.1";

/// What the window asks of a board's scene.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// Only these layers, in each owner and in the layer list; every
    /// layer when empty.
    pub layers: Vec<String>,
    /// The owners' hashes the window already has: those owners are sent
    /// as their reference and hash alone.
    pub have: Vec<String>,
    /// A token an earlier answer gave: only the owners that changed
    /// since are sent, and those gone are named in `removed`.
    pub since: Option<String>,
    pub planes: Planes,
}

/// How many tokens a board's [`Tokens`] keeps.
pub const TOKENS: usize = 4;

/// A board's last [`TOKENS`] scene tokens, most recently answered first,
/// each with the owners it stands for (shared with the answer they were
/// built for, so keeping them copies nothing).
#[derive(Clone, Debug, Default)]
pub struct Tokens {
    last: Vec<Held>,
}

#[derive(Clone, Debug)]
struct Held {
    token: String,
    layers: Vec<String>,
    owners: Arc<Vec<Owner>>,
}

impl Tokens {
    /// The owners `token` stands for, if it is kept and was asked with
    /// these `layers`.
    fn get(&self, token: &str, layers: &[String]) -> Option<Arc<Vec<Owner>>> {
        self.last
            .iter()
            .find(|h| h.token == token && h.layers == layers)
            .map(|h| h.owners.clone())
    }

    /// Keeps `token` first, with `owners`.
    fn remember(&mut self, token: &str, layers: &[String], owners: &Arc<Vec<Owner>>) {
        let held = match self.last.iter().position(|h| h.token == token) {
            Some(i) => self.last.remove(i),
            None => Held {
                token: token.to_string(),
                layers: layers.to_vec(),
                owners: owners.clone(),
            },
        };
        self.last.insert(0, held);
        self.last.truncate(TOKENS);
    }

    /// How many tokens are kept.
    pub fn len(&self) -> usize {
        self.last.len()
    }

    pub fn is_empty(&self) -> bool {
        self.last.is_empty()
    }
}

/// An answer's token: 32 hex of BLAKE3 over `ryueda.board-scene-token.1`,
/// the layers asked, and every owner's reference and hash in reference
/// order. The same owners always give the same token, on any daemon and
/// at any revision.
pub fn token(owners: &[Owner], layers: &[String]) -> String {
    // The input written out first: one update over it is far quicker
    // than one per piece.
    fn piece(b: &mut Vec<u8>, x: &[u8]) {
        b.extend_from_slice(&(x.len() as u64).to_le_bytes());
        b.extend_from_slice(x);
    }
    let mut b: Vec<u8> = Vec::with_capacity(64 + owners.len() * 80);
    piece(&mut b, b"ryueda.board-scene-token.1");
    b.extend_from_slice(&(layers.len() as u64).to_le_bytes());
    for l in layers {
        piece(&mut b, l.as_bytes());
    }
    b.extend_from_slice(&(owners.len() as u64).to_le_bytes());
    for o in owners {
        piece(&mut b, o.reference.as_bytes());
        piece(&mut b, o.hash.as_bytes());
    }
    blake3::hash(&b).to_hex()[..32].to_string()
}

/// Refuses `since` with `have`: one names a scene, the other owners.
pub fn check(ask: &Ask) -> crate::error::Result<()> {
    if ask.since.is_some() && !ask.have.is_empty() {
        return Err(crate::error::Error::new(
            crate::error::Code::InvalidParam,
            "since and have can't be asked together: since names a scene the window holds, have the owners it holds",
        )
        .with("param", "since"));
    }
    Ok(())
}

/// `board.scene`, JSON only: the board's owners and their polygons from
/// the working files, its layers with `board render`'s inks, the
/// ratsnest, the findings and the unplaced parts, every length in
/// nanometres. [`reply`] gives the bytes of [`Planes::Binary`] too.
pub fn answer(
    session: &mut crate::session::Session,
    board: &crate::id::Id,
    ask: &Ask,
) -> crate::error::Result<Value> {
    let ask = Ask {
        planes: Planes::Json,
        ..ask.clone()
    };
    reply(session, board, &ask).map(|a| a.result)
}

/// `board.scene` from the working files, as the daemon answers it.
pub fn reply(
    session: &mut crate::session::Session,
    board: &crate::id::Id,
    ask: &Ask,
) -> crate::error::Result<ryu_session::rpc::Answer> {
    check(ask)?;
    let check = {
        let _s = crate::profile::stage("scene.check");
        session.board_check(board)?
    };
    super::render::known_layers(&ask.layers, &super::render::known(&check.shapes))?;
    let owners = Arc::new(session.board_scene_owners(board)?);
    let revision = session.project().boards[board].revision.clone();
    let _s = crate::profile::stage("scene.assemble");
    let tokens = session.board_scene_tokens(board);
    let mut a = assemble(board, &check, &owners, ask, revision, tokens);
    let p = session.project();
    super::cmd::say_unreadable(&mut a.result, p, &p.boards[board]);
    let prefs = super::lint::prefs(p, &p.boards[board]);
    Ok(with_lint(a, &check, &prefs))
}

/// A scene's answer with the board's lint (ryueda 16.H): its score and
/// findings as a write's answer sees them, each with its place.
pub(crate) fn with_lint(
    mut a: ryu_session::rpc::Answer,
    c: &super::drc::BoardCheck,
    prefs: &super::lint::Lints,
) -> ryu_session::rpc::Answer {
    let _s = crate::profile::stage("scene.lint");
    let sums = super::lint::Sums::of(c, prefs);
    let found = sums.findings();
    let places = super::cmd::Places::of(&c.shapes, found.iter().map(|f| &f.refs));
    let findings: Vec<Value> = found
        .iter()
        .map(|f| {
            let mut v = super::lint::short(f);
            v["severity"] = json!(f.severity);
            v["at"] = json!(places.at(&f.refs).map(|p| [p.x, p.y]));
            v
        })
        .collect();
    a.result["lint"] = json!({"score": sums.score.value, "findings": findings});
    sums.say_left_out(&mut a.result["lint"]);
    a
}

/// [`reply`] from a check and its owners; `tokens` are the board's.
pub(crate) fn assemble(
    board: &crate::id::Id,
    c: &super::drc::BoardCheck,
    owners: &Arc<Vec<Owner>>,
    ask: &Ask,
    revision: String,
    tokens: &mut Tokens,
) -> ryu_session::rpc::Answer {
    let s = &c.shapes;
    let have: HashSet<&str> = ask.have.iter().map(String::as_str).collect();
    let keep = |l: &str| ask.layers.is_empty() || ask.layers.iter().any(|k| k == l);
    fn kept_of<'o>(owners: &'o [Owner], keep: &dyn Fn(&str) -> bool) -> Vec<&'o Owner> {
        owners
            .iter()
            .filter(|o| o.layers.keys().any(|l| keep(l)))
            .collect()
    }
    let kept = kept_of(owners, &keep);
    let stage = crate::profile::stage("scene.token");
    let now = token(owners, &ask.layers);
    // The owners sent, and those gone, since the window's token.
    let before = ask
        .since
        .as_deref()
        .and_then(|t| tokens.get(t, &ask.layers));
    let (send, removed): (Vec<&Owner>, Option<Vec<&str>>) = match &before {
        Some(was) => {
            let (send, gone) = delta(&kept, &kept_of(was, &keep));
            (send, Some(gone))
        }
        None => (kept.clone(), None),
    };
    tokens.remember(&now, &ask.layers, owners);
    drop(stage);
    let stage = crate::profile::stage("scene.sent");
    let binary = ask.planes == Planes::Binary;
    // Layers named, not drawn: binary planes and none.
    let named = ask.planes != Planes::Json;
    let sent: Vec<(Value, Vec<u8>)> = send
        .par_iter()
        .map(|o| {
            if have.contains(o.hash.as_str()) {
                return (json!({"ref": o.reference, "hash": o.hash}), Vec::new());
            }
            let shown = o.layers.iter().filter(|(l, _)| keep(l));
            let (layers, bytes) = if named {
                let mut bytes = Vec::new();
                let mut names = Vec::new();
                for (l, ps) in shown {
                    names.push(Value::String(l.clone()));
                    if binary {
                        encode_layer(&mut bytes, ps);
                    }
                }
                (Value::Array(names), bytes)
            } else {
                let layers: serde_json::Map<String, Value> = shown
                    .map(|(l, ps)| (l.clone(), Value::Array(ps.iter().map(poly_json).collect())))
                    .collect();
                (Value::Object(layers), Vec::new())
            };
            (
                json!({
                    "ref": o.reference,
                    "kind": o.kind,
                    "net": o.net,
                    "bbox": o.bbox,
                    "hash": o.hash,
                    "layers": layers,
                }),
                bytes,
            )
        })
        .collect();
    let mut bytes = Vec::new();
    let sent: Vec<Value> = sent
        .into_iter()
        .map(|(v, b)| {
            bytes.extend_from_slice(&b);
            v
        })
        .collect();
    drop(stage);
    let _stage = crate::profile::stage("scene.overlays");
    let layers: Vec<Value> = layer_list(s)
        .into_iter()
        .filter(|l| keep(l))
        .map(|l| layer_json(&l))
        .collect();
    let places = super::cmd::Places::of(s, c.findings.iter().map(|f| &f.refs));
    let findings: Vec<Value> = c
        .findings
        .iter()
        .map(|f| {
            let at = places.at(&f.refs).map(|p| json!([p.x, p.y]));
            let mut v = json!({
                "id": f.id,
                "code": f.code,
                "severity": f.severity,
                "refs": f.refs,
                "message": f.message,
                "at": at,
                "waived": f.waived.is_some(),
            });
            // The rule that judged it, for the Findings tile's Rule
            // button (ryueda 19.D); absent when no rule did.
            if let Some(r) = f.details.get("rule") {
                v["rule"] = r.clone();
            }
            v
        })
        .collect();
    let mut v = json!({
        "schema": crate::OUTPUT_SCHEMA,
        "board": format!("board/{board}"),
        "id": board.to_string(),
        "name": s.name,
        "revision": revision,
        "token": now,
        "background": super::render::BACKGROUND,
        "copper": super::stackup::names(s.n()),
        "bbox": owners_bbox(&kept),
        "layers": layers,
        "owners": sent,
        "ratsnest": super::cmd::connections(c),
        // Each net's name by its ID (#1587): what the app shows of a net.
        "nets": *s.net_names,
        "findings": findings,
        "unplaced": super::cmd::unplaced_refs(c),
        "errors": c.errors(),
        "warnings": c.warnings(),
    });
    if let Some(r) = c.import_rounding(&[], 0) {
        v["import_rounding"] = r;
    }
    match (&ask.since, removed) {
        (Some(t), Some(gone)) => {
            v["since"] = json!(t);
            v["removed"] = json!(gone);
        }
        (Some(_), None) => v["whole"] = json!(true),
        _ => {}
    }
    if binary {
        ryu_session::rpc::Answer::bytes(v, PLANES, bytes)
    } else {
        ryu_session::rpc::Answer::json(v)
    }
}

/// What a compare scene is drawn against (plan 14.B): the revision as
/// asked and its commit, its board's owners, the compare decided by
/// [`crate::board::diff::compare`], why the revision's board doesn't
/// check if it doesn't, and the diff colours (added, changed, removed).
pub struct Against {
    pub rev: String,
    pub commit: String,
    pub then: Arc<Vec<Owner>>,
    pub compare: crate::board::diff::Compare,
    pub invalid: Option<crate::error::Error>,
    pub diff: [[u8; 3]; 3],
}

/// [`assemble`], and with `against` the compare's members (plan 14.B):
/// `against`, `marks` (every marked owner, whole on every answer, so a
/// `since` answer keeps them), the revision's `ghosts` (always JSON, on
/// the layers asked), `leaders`, `counts` and the `diff` colours.
pub(crate) fn assemble_compared(
    board: &crate::id::Id,
    c: &super::drc::BoardCheck,
    owners: &Arc<Vec<Owner>>,
    ask: &Ask,
    revision: String,
    tokens: &mut Tokens,
    against: Option<&Against>,
) -> ryu_session::rpc::Answer {
    let mut a = assemble(board, c, owners, ask, revision, tokens);
    let Some(x) = against else {
        return a;
    };
    let keep = |l: &str| ask.layers.is_empty() || ask.layers.iter().any(|k| k == l);
    let v = &mut a.result;
    let mut head = json!({"rev": x.rev, "commit": x.commit});
    if let Some(e) = &x.invalid {
        head["invalid"] = json!(e);
    }
    v["against"] = head;
    v["marks"] = Value::Object(
        x.compare
            .marks
            .iter()
            .map(|(r, m)| (r.clone(), json!(m.name())))
            .collect(),
    );
    v["ghosts"] = Value::Array(
        x.then
            .iter()
            .filter(|o| x.compare.ghosts.contains(&o.reference))
            .filter_map(|o| {
                let layers: serde_json::Map<String, Value> = o
                    .layers
                    .iter()
                    .filter(|(l, _)| keep(l))
                    .map(|(l, ps)| (l.clone(), Value::Array(ps.iter().map(poly_json).collect())))
                    .collect();
                (!layers.is_empty())
                    .then(|| json!({"ref": o.reference, "kind": o.kind, "layers": layers}))
            })
            .collect(),
    );
    v["leaders"] = Value::Array(
        x.compare
            .leaders
            .iter()
            .map(|(r, f, t)| json!({"ref": r, "from": f, "to": t}))
            .collect(),
    );
    v["counts"] = json!(x.compare.counts);
    v["diff"] = json!({"added": x.diff[0], "changed": x.diff[1], "removed": x.diff[2]});
    a
}

/// The working board `board` (its owners `now`) compared against `rev`
/// (plan 14.B): the revision's board from the session's kept ones, the
/// objects that changed between the revision's files and the working
/// ones, the compare, and the style's dark-theme diff colours. A
/// compare against `working` is refused.
pub fn compared(
    session: &mut crate::session::Session,
    board: &crate::id::Id,
    rev: &str,
    now: &[Owner],
    old_fills: bool,
) -> crate::error::Result<Against> {
    use crate::error::{Code, Error};
    if rev == "working" {
        return Err(Error::new(
            Code::InvalidParam,
            "a compare is against a Git revision: the working files are what it compares",
        )
        .with("param", "compare"));
    }
    let (commit, key, then, then_files) = session.at_files(rev)?;
    let at = session.board_at(&key, &then, board);
    let now_files = session.files();
    let id = board.to_string();
    let objs = crate::board::diff::objects(&then_files, &now_files, &id, false);
    let (board_file, _) = crate::board::diff::board_files(&then_files, &now_files, &id, false);
    // Labels name placements' parts: flattened only when one changed.
    let stand = |p: &crate::project::Project| {
        p.boards
            .get(board)
            .and_then(|b| crate::board::diff::standing(p, b))
    };
    let labels = if objs.iter().any(|o| o.kind == "placements") {
        crate::board::diff::Labels {
            from: stand(&then).map(|s| s.2).unwrap_or_default(),
            to: stand(session.project()).map(|s| s.2).unwrap_or_default(),
        }
    } else {
        Default::default()
    };
    let (then_owners, invalid) = match at {
        Ok(Some(a)) => (a.owners.clone(), None),
        Ok(None) => (Arc::new(Vec::new()), None),
        Err(e) => (Arc::new(Vec::new()), Some(e)),
    };
    let compare = crate::board::diff::compare(
        &id,
        &objs,
        &labels,
        now,
        &then_owners,
        board_file.as_ref(),
        old_fills,
    );
    let roles = crate::cascade::Layers::of(session.project()).roles(ryusch::style::Theme::Dark);
    let rgb = |r: ryusch::style::Role| roles.get(&r).map_or([0, 0, 0], |c| [c.0, c.1, c.2]);
    Ok(Against {
        rev: rev.to_owned(),
        commit,
        then: then_owners,
        compare,
        invalid,
        diff: [
            rgb(ryusch::style::Role::DiffAdded),
            rgb(ryusch::style::Role::DiffChanged),
            rgb(ryusch::style::Role::DiffRemoved),
        ],
    })
}

/// `board.scene --compare REV` from the working files (plan 14.B).
pub fn reply_compare(
    session: &mut crate::session::Session,
    board: &crate::id::Id,
    ask: &Ask,
    rev: &str,
) -> crate::error::Result<ryu_session::rpc::Answer> {
    check(ask)?;
    let c = session.board_check(board)?;
    let owners = Arc::new(session.board_scene_owners(board)?);
    let against = compared(session, board, rev, &owners, !ask.layers.is_empty())?;
    // A layer only the revision draws on is one too.
    let mut known = super::render::known(&c.shapes);
    for l in against.then.iter().flat_map(|o| o.layers.keys()) {
        if !known.contains(l) {
            known.push(l.clone());
        }
    }
    super::render::known_layers(&ask.layers, &known)?;
    let revision = session.project().boards[board].revision.clone();
    let tokens = session.board_scene_tokens(board);
    let a = assemble_compared(board, &c, &owners, ask, revision, tokens, Some(&against));
    let prefs = super::lint::prefs(session.project(), &session.project().boards[board]);
    Ok(with_lint(a, &c, &prefs))
}

/// The owners of `now` (sorted by reference) whose hash isn't `was`'s,
/// and the references of `was` (sorted) that `now` lacks.
fn delta<'a, 'b>(now: &[&'a Owner], was: &[&'b Owner]) -> (Vec<&'a Owner>, Vec<&'b str>) {
    let (mut send, mut gone) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    while i < now.len() || j < was.len() {
        match (now.get(i), was.get(j)) {
            (Some(o), Some(w)) => match o.reference.cmp(&w.reference) {
                std::cmp::Ordering::Less => {
                    send.push(*o);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    gone.push(w.reference.as_str());
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    if o.hash != w.hash {
                        send.push(*o);
                    }
                    i += 1;
                    j += 1;
                }
            },
            (Some(o), None) => {
                send.push(*o);
                i += 1;
            }
            (None, Some(w)) => {
                gone.push(w.reference.as_str());
                j += 1;
            }
            (None, None) => break,
        }
    }
    (send, gone)
}

/// One layer's polygons in [`PLANES`]' form.
fn encode_layer(out: &mut Vec<u8>, polys: &[Polygon]) {
    varint(out, polys.len() as u64);
    for p in polys {
        varint(out, 1 + p.holes.len() as u64);
        for ring in std::iter::once(&p.outer).chain(&p.holes) {
            encode_ring(out, ring.iter().map(|q| [q.x, q.y]), ring.len());
        }
    }
}

/// One layer's polygons, each its rings of `[x, y]` (the outer first),
/// in [`PLANES`]' form: the bytes [`reply`] writes for them. For other
/// clients' tests.
pub fn encode_polygons(out: &mut Vec<u8>, polys: &[Vec<Vec<[i64; 2]>>]) {
    varint(out, polys.len() as u64);
    for p in polys {
        varint(out, p.len() as u64);
        for ring in p {
            encode_ring(out, ring.iter().copied(), ring.len());
        }
    }
}

fn encode_ring(out: &mut Vec<u8>, ring: impl Iterator<Item = [i64; 2]>, n: usize) {
    varint(out, n as u64);
    let (mut x, mut y) = (0i64, 0i64);
    for [qx, qy] in ring {
        varint(out, zigzag(qx.wrapping_sub(x)));
        varint(out, zigzag(qy.wrapping_sub(y)));
        (x, y) = (qx, qy);
    }
}

fn zigzag(n: i64) -> u64 {
    ((n << 1) ^ (n >> 63)) as u64
}

/// Unsigned LEB128: seven bits a byte, low first, the high bit set on
/// every byte but the last.
fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push((n as u8) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// A polygon as rings of `[x, y]`, the outer first.
pub type Rings = Vec<Vec<[i64; 2]>>;

/// One owner's layers and their polygons, as [`decode_planes`] reads them.
pub type OwnerPlanes = Vec<(String, Vec<Rings>)>;

/// [`PLANES`]' bytes read back for the layers `names` gives per owner,
/// in order: each layer's polygons as rings of `[x, y]`, the outer
/// first. For tests and clients other than the window (which reads them
/// itself).
pub fn decode_planes(bytes: &[u8], names: &[Vec<String>]) -> Option<Vec<OwnerPlanes>> {
    let mut at = 0usize;
    let mut read = || -> Option<u64> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *bytes.get(at)?;
            at += 1;
            n |= u64::from(b & 0x7f) << shift;
            if b < 0x80 {
                return Some(n);
            }
        }
        None
    };
    let unzig = |n: u64| ((n >> 1) as i64) ^ -((n & 1) as i64);
    let mut out = Vec::new();
    for owner in names {
        let mut layers = Vec::new();
        for l in owner {
            let mut polys = Vec::new();
            for _ in 0..read()? {
                let mut rings = Vec::new();
                for _ in 0..read()? {
                    let mut ring = Vec::new();
                    let (mut x, mut y) = (0i64, 0i64);
                    for _ in 0..read()? {
                        x = x.wrapping_add(unzig(read()?));
                        y = y.wrapping_add(unzig(read()?));
                        ring.push([x, y]);
                    }
                    rings.push(ring);
                }
                polys.push(rings);
            }
            layers.push((l.clone(), polys));
        }
        out.push(layers);
    }
    (at == bytes.len()).then_some(out)
}

/// Shapes drawn alone (ryueda 19.E: a library footprint's preview), as
/// `board.scene` answers a board with JSON planes: its owners on every
/// layer, the layers with their inks, the background and the bounds. No
/// ratsnest, findings, unplaced parts or token: a footprint alone has
/// none, and is asked again whole.
pub fn alone(s: &BoardShapes) -> Value {
    let owners = owners(s, &mut Flattened::default());
    let all: Vec<&Owner> = owners.iter().collect();
    let sent: Vec<Value> = owners
        .iter()
        .map(|o| {
            let layers: serde_json::Map<String, Value> = o
                .layers
                .iter()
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
    json!({
        "schema": crate::OUTPUT_SCHEMA,
        "name": s.name,
        "background": super::render::BACKGROUND,
        "copper": super::stackup::names(s.n()),
        "bbox": owners_bbox(&all),
        "layers": layer_list(s).iter().map(|l| layer_json(l)).collect::<Vec<_>>(),
        "owners": sent,
        "ratsnest": [],
        "findings": [],
        "unplaced": [],
        "errors": 0,
        "warnings": 0,
    })
}

/// Every layer `board render` knows on this board, then any other a
/// drawing is on, in `board render`'s order; the room layer only on a
/// board with rooms (ryueda 16.E), so no earlier board's scene moves.
fn layer_list(s: &BoardShapes) -> Vec<String> {
    let mut out = super::render::layers(s.n());
    if s.rooms.is_empty() {
        out.retain(|l| l != "room");
    }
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

    #[test]
    fn the_scene_puts_a_vias_and_pads_copper_only_where_it_is() {
        use crate::board::testing::{MM, UM, board};
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("v0", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM);
        s.vias[0].layers[2] = None;
        s.through(
            "j1",
            "1",
            (10 * MM, 5 * MM),
            1_700 * UM,
            1_000 * UM,
            Some("a"),
        );
        s.pads[0].layers[1] = None;
        let nets = HashMap::new();
        let puts = puts(&s, &nets);
        let on = |owner: &str, layer: &str| {
            puts.iter()
                .any(|p| p.owner.ends_with(owner) && p.layer == layer)
        };
        assert!(!on("j1/1", "copper.in1"));
        assert!(on("j1/1", "copper.in2"));
    }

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
    fn a_reference_is_located_by_its_owner_or_those_under_it() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let s = crate::board::shapes::build(&p, &p.boards[&id]).unwrap();
        let sc = owners(&s, &mut Flattened::default());
        let pad = sc.iter().find(|o| o.kind == "pad").unwrap();
        let at = locate(&sc, &pad.reference).unwrap();
        assert_eq!((at.bbox, at.side), (pad.bbox, "top"));
        // A part that draws is its own box; one that doesn't, its pads'.
        let (part, _) = pad.reference.rsplit_once('/').unwrap();
        let own = sc.iter().find(|o| o.reference == part).unwrap();
        assert_eq!(locate(&sc, part).unwrap().bbox, own.bbox);
        let pads_only: Vec<Owner> = sc.iter().filter(|o| o.reference != part).cloned().collect();
        let pads = locate(&pads_only, part).unwrap();
        let mut want = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
        for o in pads_only
            .iter()
            .filter(|o| o.reference.starts_with(&format!("{part}/")))
        {
            want = [
                want[0].min(o.bbox[0]),
                want[1].min(o.bbox[1]),
                want[2].max(o.bbox[2]),
                want[3].max(o.bbox[3]),
            ];
        }
        assert_eq!(pads.bbox, want);
        assert_eq!(locate(&sc, &format!("{}:Q99", s.id)), None);
        // `R1` doesn't take `R10`'s pads.
        assert_eq!(locate(&sc, &format!("{part}0")), None);
        // A net is every owner claiming it; one nothing claims, nothing.
        let net = sc.iter().find_map(|o| o.net.clone()).unwrap();
        let on: Vec<&Owner> = sc.iter().filter(|o| o.net.as_ref() == Some(&net)).collect();
        let mut want = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
        for o in &on {
            want = [
                want[0].min(o.bbox[0]),
                want[1].min(o.bbox[1]),
                want[2].max(o.bbox[2]),
                want[3].max(o.bbox[3]),
            ];
        }
        let at = locate(&sc, &format!("{}:net:{net}", s.id)).unwrap();
        assert_eq!(at.bbox, want);
        assert_eq!(locate(&sc, &format!("{}:net:nope", s.id)), None);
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

    #[test]
    fn planes_none_names_each_owners_layers_and_sends_no_polygons() {
        let (_dir, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse(crate::board::shapes::tests::BOARD, "board").unwrap();
        let full = answer(&mut s, &b, &Ask::default()).unwrap();
        let brief = reply(
            &mut s,
            &b,
            &Ask {
                planes: Planes::None,
                ..Ask::default()
            },
        )
        .unwrap()
        .result;
        let (full, brief) = (
            full["owners"].as_array().unwrap(),
            brief["owners"].as_array().unwrap(),
        );
        assert_eq!(full.len(), brief.len());
        for (f, o) in full.iter().zip(brief) {
            for k in ["ref", "kind", "net", "bbox", "hash"] {
                assert_eq!(f[k], o[k], "{k} of {}", f["ref"]);
            }
            let names: Vec<&String> = f["layers"].as_object().unwrap().keys().collect();
            assert_eq!(o["layers"], json!(names), "{}", f["ref"]);
        }
    }

    #[test]
    fn since_a_token_only_what_moved_is_sent_and_what_went_is_named() {
        use crate::board::shapes::tests::{BOARD, move_via, session_with_via_in_pour};
        let (dir, mut s) = session_with_via_in_pour();
        let b = crate::id::Id::parse(BOARD, "board").unwrap();
        let first = answer(&mut s, &b, &Ask::default()).unwrap();
        let t0 = first["token"].as_str().unwrap().to_owned();
        assert_eq!(t0.len(), 32);
        assert!(first.get("since").is_none() && first.get("whole").is_none());
        let hash = |v: &Value, kind: &str| -> Vec<(String, String)> {
            v["owners"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["kind"] == kind)
                .map(|o| {
                    (
                        o["ref"].as_str().unwrap().into(),
                        o["hash"].as_str().unwrap().into(),
                    )
                })
                .collect()
        };
        // Nothing moved: nothing sent, the same token.
        let same = answer(
            &mut s,
            &b,
            &Ask {
                since: Some(t0.clone()),
                ..Ask::default()
            },
        )
        .unwrap();
        assert_eq!(same["token"], t0.as_str());
        assert_eq!(same["since"], t0.as_str());
        assert_eq!(same["owners"], json!([]));
        assert_eq!(same["removed"], json!([]));
        assert_eq!(same["bbox"], first["bbox"], "overlays are whole");
        assert_eq!(same["layers"], first["layers"]);
        // The via a millimetre right: the via, and the pour if its hash
        // moved, and nothing else.
        move_via(dir.path(), 1_000_000);
        s.refresh_changes().unwrap();
        let moved = answer(
            &mut s,
            &b,
            &Ask {
                since: Some(t0.clone()),
                ..Ask::default()
            },
        )
        .unwrap();
        let t1 = moved["token"].as_str().unwrap().to_owned();
        assert_ne!(t1, t0);
        assert_eq!(moved["since"], t0.as_str());
        assert_eq!(moved["removed"], json!([]));
        let whole = answer(&mut s, &b, &Ask::default()).unwrap();
        assert_eq!(whole["token"], t1.as_str(), "the token names the content");
        let pour_moved = hash(&first, "pour") != hash(&whole, "pour");
        let mut want: Vec<&str> = whole["owners"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["kind"] == "via" || (pour_moved && o["kind"] == "pour"))
            .map(|o| o["ref"].as_str().unwrap())
            .collect();
        want.sort();
        let got: Vec<&str> = moved["owners"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["ref"].as_str().unwrap())
            .collect();
        assert_eq!(got, want, "{moved}");
        assert!(
            moved["owners"]
                .as_array()
                .unwrap()
                .iter()
                .all(|o| o["layers"].is_object())
        );
        // The via gone: named in removed, with whatever else went with it
        // (the pour, which then fills nothing).
        let via = hash(&whole, "via")[0].0.clone();
        std::fs::remove_file(dir.path().join("board/boards/b/vias/v1.json")).unwrap();
        s.refresh_changes().unwrap();
        let gone = answer(
            &mut s,
            &b,
            &Ask {
                since: Some(t1.clone()),
                ..Ask::default()
            },
        )
        .unwrap();
        let after = answer(&mut s, &b, &Ask::default()).unwrap();
        let refs = |v: &Value| -> std::collections::BTreeSet<String> {
            v["owners"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| o["ref"].as_str().unwrap().to_owned())
                .collect()
        };
        let went: Vec<String> = refs(&whole).difference(&refs(&after)).cloned().collect();
        assert!(went.contains(&via));
        assert_eq!(gone["removed"], json!(went), "{gone}");
        // A token the session doesn't know: whole.
        let unknown = answer(
            &mut s,
            &b,
            &Ask {
                since: Some("0".repeat(32)),
                ..Ask::default()
            },
        )
        .unwrap();
        assert_eq!(unknown["whole"], true);
        assert!(unknown.get("removed").is_none() && unknown.get("since").is_none());
        let now = answer(&mut s, &b, &Ask::default()).unwrap();
        assert_eq!(unknown["owners"], now["owners"]);
        // since with have is refused.
        let e = answer(
            &mut s,
            &b,
            &Ask {
                since: Some(t1),
                have: vec!["x".into()],
                ..Ask::default()
            },
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidParam);
    }

    #[test]
    fn a_session_keeps_four_tokens_a_board() {
        use crate::board::shapes::tests::{BOARD, session_with_via_in_pour};
        let (_dir, mut s) = session_with_via_in_pour();
        let b = crate::id::Id::parse(BOARD, "board").unwrap();
        let mut tokens = Vec::new();
        for l in [
            "copper.top",
            "copper.bottom",
            "drill",
            "outline",
            "mask.top",
        ] {
            let v = answer(
                &mut s,
                &b,
                &Ask {
                    layers: vec![l.into()],
                    ..Ask::default()
                },
            )
            .unwrap();
            tokens.push(v["token"].as_str().unwrap().to_owned());
        }
        assert_eq!(s.board_scene_tokens(&b).len(), TOKENS);
        let ask = |t: &str, l: &str| Ask {
            layers: vec![l.into()],
            since: Some(t.into()),
            ..Ask::default()
        };
        assert_eq!(
            answer(&mut s, &b, &ask(&tokens[0], "copper.top")).unwrap()["whole"],
            true,
            "evicted"
        );
        let kept = answer(&mut s, &b, &ask(&tokens[4], "mask.top")).unwrap();
        assert!(kept.get("whole").is_none(), "{kept}");
        // A token asked with other layers isn't a delta for these.
        assert_eq!(
            answer(&mut s, &b, &ask(&tokens[4], "drill")).unwrap()["whole"],
            true
        );
    }

    /// Where a finding is, looked up alone: every shape of the board asked
    /// for each reference (what [`crate::board::cmd::Places`] replaced).
    fn place_alone(s: &BoardShapes, refs: &[String]) -> Option<[i64; 2]> {
        let mut all = Vec::new();
        for r in refs {
            let r = strip_sub(r);
            let pads = s.pads.iter().filter(|p| p.reference == r);
            all.extend(pads.filter_map(|p| p.copper.bounds()));
            let courts = s.courtyards.iter().filter(|c| c.owner == r);
            all.extend(courts.filter_map(|c| c.shape.bounds()));
            let drawn = s.layers.values().flatten().filter(|(o, _)| o == r);
            all.extend(drawn.filter_map(|(_, x)| x.bounds()));
        }
        let b = all.into_iter().reduce(|a, b| a.union(b))?;
        Some([(b.min.x + b.max.x) / 2, (b.min.y + b.max.y) / 2])
    }

    #[test]
    fn findings_places_looked_up_together_are_each_ones_alone() {
        use crate::board::cmd::Places;
        use crate::board::shapes::tests::{BOARD, placed_session, session_with_via_in_pour};
        let (_d1, mut pour) = session_with_via_in_pour();
        let (_d2, mut parts, id) = placed_session();
        let board = crate::id::Id::parse(BOARD, "board").unwrap();
        let (mut shapes, mut pads) = (0, 0);
        for s in [pour.board_shapes(&board), parts.board_shapes(&id)] {
            let s = s.unwrap();
            let mut names: Vec<String> = s.pads.iter().map(|p| p.reference.clone()).collect();
            names.extend(s.courtyards.iter().map(|c| c.owner.clone()));
            names.extend(s.layers.values().flatten().map(|(o, _)| o.clone()));
            names.sort();
            names.dedup();
            assert!(!names.is_empty());
            (shapes, pads) = (shapes + names.len(), pads + s.pads.len());
            // Each alone, a part of each, one named with the next, one no
            // shape has, and none.
            let mut refs: Vec<Vec<String>> = vec![vec![], vec!["main:gone".into()]];
            for (i, n) in names.iter().enumerate() {
                refs.push(vec![n.clone()]);
                refs.push(vec![format!("{n}#1"), "main:gone".into()]);
                refs.push(vec![n.clone(), names[(i + 1) % names.len()].clone()]);
            }
            let places = Places::of(&s, &refs);
            let mut somewhere = 0;
            for r in &refs {
                let at = places.at(r).map(|p| [p.x, p.y]);
                assert_eq!(at, place_alone(&s, r), "{r:?}");
                somewhere += usize::from(at.is_some());
            }
            assert!(somewhere > names.len(), "{somewhere} of {}", refs.len());
        }
        assert!(shapes > 5 && pads > 1, "{shapes} shapes, {pads} pads");
    }

    /// #2618: the scale board's 1,000 findings each looked over all its
    /// shapes, 150 ms of every scene.
    #[test]
    fn a_scene_looks_over_the_boards_shapes_once_however_many_findings() {
        use crate::board::cmd::PASSES;
        use crate::board::shapes::tests::{BOARD, session_with_via_in_pour};
        let (_dir, mut s) = session_with_via_in_pour();
        let b = crate::id::Id::parse(BOARD, "board").unwrap();
        let before = PASSES.with(|n| n.get());
        let v = answer(&mut s, &b, &Ask::default()).unwrap();
        let found = v["findings"].as_array().unwrap().len();
        assert!(found > 2, "{found} findings: too few to tell");
        // One for the board's findings and one for its lint's.
        let passes = PASSES.with(|n| n.get()) - before;
        assert!(passes <= 2, "{passes} passes for {found} findings");
    }

    #[test]
    fn binary_planes_are_the_json_polygons_exactly() {
        use crate::board::shapes::tests::{BOARD, session_with_via_in_pour};
        let (_dir, mut s) = session_with_via_in_pour();
        let b = crate::id::Id::parse(BOARD, "board").unwrap();
        let j = reply(&mut s, &b, &Ask::default()).unwrap();
        assert!(j.binary.is_none());
        let a = reply(
            &mut s,
            &b,
            &Ask {
                planes: Planes::Binary,
                ..Ask::default()
            },
        )
        .unwrap();
        assert_eq!(a.result["binary"]["encoding"], PLANES);
        let bytes = a.binary.unwrap();
        let names: Vec<Vec<String>> = a.result["owners"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                o["layers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| l.as_str().unwrap().into())
                    .collect()
            })
            .collect();
        let got = decode_planes(&bytes, &names).expect("every byte read");
        let want: Vec<OwnerPlanes> = j.result["owners"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                o["layers"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(l, ps)| (l.clone(), serde_json::from_value(ps.clone()).unwrap()))
                    .collect()
            })
            .collect();
        assert_eq!(got, want);
        // The head is the JSON answer but for the layers.
        let strip = |mut v: Value| {
            v.as_object_mut().unwrap().remove("binary");
            for o in v["owners"].as_array_mut().unwrap() {
                o.as_object_mut().unwrap().remove("layers");
            }
            v
        };
        assert_eq!(strip(a.result.clone()), strip(j.result));
    }

    #[test]
    fn the_planes_bytes_are_varints_of_zigzag_deltas() {
        let p = |pts: &[(i64, i64)]| Polygon {
            outer: pts.iter().map(|&(x, y)| PPoint { x, y }).collect(),
            holes: vec![],
        };
        let mut out = Vec::new();
        encode_layer(&mut out, &[p(&[(1, -1), (65, -1), (0, 0)])]);
        // 1 polygon, 1 ring, 3 points: (+1, -1), (+64, 0), (-65, +1).
        assert_eq!(out, [1, 1, 3, 2, 1, 128, 1, 0, 129, 1, 2]);
        let mut same = Vec::new();
        encode_polygons(&mut same, &[vec![vec![[1, -1], [65, -1], [0, 0]]]]);
        assert_eq!(same, out);
        let back = decode_planes(&out, &[vec!["l".into()]]).unwrap();
        assert_eq!(
            back,
            vec![vec![(
                "l".to_string(),
                vec![vec![vec![[1, -1], [65, -1], [0, 0]]]]
            )]]
        );
        assert!(decode_planes(&out[..5], &[vec!["l".into()]]).is_none());
        let mut big = Vec::new();
        varint(&mut big, u64::MAX);
        assert_eq!(big.len(), 10);
        assert_eq!(zigzag(i64::MIN), u64::MAX);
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

    #[test]
    fn a_compare_answer_carries_marks_ghosts_leaders_and_counts() {
        let (_d, p, b) = crate::board::shapes::tests::via_in_pour();
        let c = crate::board::drc::check(&p, &b).unwrap();
        let owners = Arc::new(owners(&c.shapes, &mut Flattened::default()));
        let via = owners
            .iter()
            .find(|o| o.kind == "via")
            .unwrap()
            .reference
            .clone();
        let mut cmp = crate::board::diff::Compare::default();
        cmp.marks
            .insert(via.clone(), crate::board::diff::Mark::Changed);
        cmp.ghosts.insert(via.clone());
        cmp.leaders.push((via.clone(), [0, 0], [1, 1]));
        cmp.counts.changed = 1;
        let against = Against {
            rev: "HEAD".into(),
            commit: "c0ffee".into(),
            then: owners.clone(),
            compare: cmp,
            invalid: None,
            diff: [[1, 2, 3], [4, 5, 6], [7, 8, 9]],
        };
        let v = assemble_compared(
            &b.id,
            &c,
            &owners,
            &Ask::default(),
            b.revision.clone(),
            &mut Tokens::default(),
            Some(&against),
        )
        .result;
        assert_eq!(v["against"], json!({"rev": "HEAD", "commit": "c0ffee"}));
        assert_eq!(v["marks"][&via], "changed");
        assert_eq!(v["ghosts"][0]["ref"], json!(via));
        assert!(
            v["ghosts"][0]["layers"]
                .as_object()
                .is_some_and(|l| !l.is_empty())
        );
        assert_eq!(v["leaders"][0]["to"], json!([1, 1]));
        assert_eq!(v["counts"]["changed"], 1);
        assert_eq!(v["diff"]["removed"], json!([7, 8, 9]));
        // Ghosts keep to the layers asked.
        let drill = assemble_compared(
            &b.id,
            &c,
            &owners,
            &Ask {
                layers: vec!["outline".into()],
                ..Ask::default()
            },
            b.revision.clone(),
            &mut Tokens::default(),
            Some(&against),
        )
        .result;
        assert_eq!(
            drill["ghosts"],
            json!([]),
            "the via draws nothing on outline"
        );
        // Without a compare: none of these.
        let plain = assemble(
            &b.id,
            &c,
            &owners,
            &Ask::default(),
            b.revision.clone(),
            &mut Tokens::default(),
        )
        .result;
        for k in ["against", "marks", "ghosts", "leaders", "counts", "diff"] {
            assert!(plain.get(k).is_none(), "{k}");
        }
    }
}
