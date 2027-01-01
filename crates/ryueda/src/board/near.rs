//! Spatial queries (ryueda 17.A, design 1358): what lies within a
//! distance of a point or a reference (`board near`), and the overlaps an
//! agent would otherwise compute itself (`board overlaps`). Pure functions
//! over a board's kept check; distances exact, an uncertain one counted as
//! within.

use super::connect::Connectivity;
use super::layout::Key;
use super::measure::{Target, full, target};
use super::shapes::BoardShapes;
use crate::error::{Code, Error, Result};
use ryu_board::geom::{Nm, Point, Rect};
use ryu_copper::measure::{self, Body, BodyOptions};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The farthest `board near` reaches: 50 mm.
pub const NEAR_MAX_NM: Nm = 50_000_000;
/// The most items one answer lists; the rest are counted.
pub const NEAR_MAX_ITEMS: usize = 500;

/// Where a query starts.
#[derive(Clone, Debug)]
pub enum From {
    Point(Point),
    /// A reference as `board measure` takes it (`R1/1`, `track/t1`,
    /// `via/v1`, `hole/h1`, `R1/1#hole`, `R1`, `net:NAME`).
    Ref(String),
    /// Several references' copper together (stage 19's `within` term).
    Refs(Vec<String>),
}

/// What a query keeps: every kind, layer and net when a set is empty.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub kinds: BTreeSet<String>,
    /// Layer names as `board show` gives them (`top`, `in1`, `bottom`),
    /// or whole (`copper.top`, `silk.bottom`, `courtyard.top`).
    pub layers: BTreeSet<String>,
    pub nets: BTreeSet<String>,
}

/// The kinds `--kind` takes.
pub const KINDS: &[&str] = &[
    "pad",
    "track",
    "via",
    "pour",
    "graphic",
    "hole",
    "courtyard",
    "designator",
    "silk",
    "keepout",
    "mask",
];

impl Filter {
    fn kind(&self, k: &str) -> bool {
        self.kinds.is_empty() || self.kinds.contains(k)
    }

    fn layer(&self, name: Option<&str>) -> bool {
        if self.layers.is_empty() {
            return true;
        }
        let Some(n) = name else {
            return false;
        };
        let short = n.rsplit('.').next().unwrap_or(n);
        self.layers
            .iter()
            .any(|l| l == n || (n.starts_with("copper.") && l == short))
    }

    fn net(&self, net: Option<&str>) -> bool {
        self.nets.is_empty() || net.is_some_and(|n| self.nets.contains(n))
    }
}

/// One item within reach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Near {
    pub reference: String,
    pub kind: &'static str,
    pub layer: Option<String>,
    pub net: Option<String>,
    pub distance_nm: Nm,
    pub exact: bool,
    pub bound_nm: Nm,
    /// The nearest point on the query's side, then on the item.
    pub at: [Point; 2],
    /// What else the item says of itself: a hole's and a keepout's
    /// clearance (ryueda 23.D, #1705).
    pub extra: serde_json::Map<String, Value>,
}

impl Near {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "reference": self.reference,
            "kind": self.kind,
            "distance_nm": self.distance_nm,
            "exact": self.exact,
            "bound_nm": self.bound_nm,
            "at": [[self.at[0].x, self.at[0].y], [self.at[1].x, self.at[1].y]],
        });
        if let Some(l) = &self.layer {
            v["layer"] = json!(l);
        }
        if let Some(n) = &self.net {
            v["net"] = json!(n);
        }
        for (k, x) in &self.extra {
            v[k] = x.clone();
        }
        v
    }
}

/// A hole's kind and net, as DRC judges its clearance (ryueda 23.D). A
/// plated board hole has its ring's net, and DRC's floor for an unplated
/// one (`drc::hole_clearance`'s `kind_of`), so that is its kind here too:
/// no answer gives a clearance DRC doesn't judge by (#2890).
pub(crate) fn hole_kind_net(
    s: &BoardShapes,
    h: &super::shapes::HoleInfo,
) -> (super::preset::HoleKind, Option<String>) {
    use super::preset::HoleKind;
    use super::shapes::HoleOf;
    match &h.of {
        HoleOf::Via(v) => (
            HoleKind::Via,
            s.vias.iter().find(|x| &x.id == v).map(|x| x.net.clone()),
        ),
        HoleOf::Pad { occ, pad } => (
            if h.plated {
                HoleKind::Pth
            } else {
                HoleKind::Npth
            },
            s.pads
                .iter()
                .find(|x| &x.occurrence == occ && &x.pad == pad)
                .and_then(|x| x.net.clone()),
        ),
        HoleOf::Hole(id) => (
            HoleKind::Npth,
            (s.pads.iter())
                .find(|p| p.hole.as_ref() == Some(id))
                .and_then(|p| p.net.clone()),
        ),
    }
}

/// A hole's clearance as `board near` and `rules explain` give it: the
/// outer layers', and the inner layers' when it differs.
pub(crate) fn hole_clearance_json(
    s: &BoardShapes,
    rules: &super::rules::Rules,
    h: &super::shapes::HoleInfo,
) -> Value {
    let (kind, net) = hole_kind_net(s, h);
    let of = [rules.subject_hole(h, net.as_deref())];
    let outer = super::drc::hole_need(rules, kind, false, &of);
    let inner = super::drc::hole_need(rules, kind, true, &of);
    let mut c = super::drc::clearance_json(&outer);
    if inner.value != outer.value && s.n() > 2 {
        c["inner"] = super::drc::clearance_json(&inner);
    }
    c
}

/// A keepout's clearance as `board near` gives it (ryueda 23.D): 0, as
/// DRC judges keepouts, what it keeps, where it comes from, and how far
/// a track's and a via's centre must stay off it.
fn keepout_extra(
    k: &super::shapes::KeepoutInfo,
    rules: &super::rules::Rules,
) -> serde_json::Map<String, Value> {
    let mut e = serde_json::Map::new();
    e.insert(
        "clearance".into(),
        json!({"value_nm": 0, "source": "ryueda"}),
    );
    e.insert("keeps".into(), json!(k.keeps));
    let from = match &k.part {
        Some(_) => {
            let after = k
                .reference
                .split_once(':')
                .map_or(k.reference.as_str(), |x| x.1);
            let label = after.split_once('#').map_or(after, |x| x.0);
            json!({"source": "footprint", "id": label})
        }
        None => json!({"source": "board"}),
    };
    e.insert("from".into(), from);
    e.insert(
        "reach".into(),
        json!({
            "track_nm": rules.track_width_default(None).value / 2,
            "via_nm": rules.via_default(None).0.diameter_nm / 2,
        }),
    );
    e
}

/// The query's own bodies by copper layer, every body it has, and what
/// to leave out of the answer.
struct Source {
    by_layer: BTreeMap<usize, Vec<Body>>,
    all: Vec<Body>,
    own_keys: BTreeSet<Key>,
    own_refs: BTreeSet<String>,
}

fn source(c: &Connectivity, s: &BoardShapes, from: &From) -> Result<Source> {
    let n = c.built.layers.len().max(1);
    let mut src = Source {
        by_layer: BTreeMap::new(),
        all: Vec::new(),
        own_keys: BTreeSet::new(),
        own_refs: BTreeSet::new(),
    };
    let refs: Vec<&str> = match from {
        From::Point(p) => {
            let b = Body::point(*p);
            for l in 0..n {
                src.by_layer.entry(l).or_default().push(b.clone());
            }
            src.all.push(b);
            return Ok(src);
        }
        From::Ref(r) => vec![r.as_str()],
        From::Refs(rs) => rs.iter().map(String::as_str).collect(),
    };
    for r in refs {
        src.own_refs.insert(full(&c.built.board, r));
        match target(c, s, r)? {
            Target::Copper(by, _) => {
                for (l, pieces) in by {
                    for (b, k) in pieces {
                        if let Some((k, _)) = k {
                            src.own_keys.insert(k);
                        }
                        src.by_layer.entry(l).or_default().push(b.clone());
                        src.all.push(b);
                    }
                }
            }
            other => {
                let b = other.plane().expect("not copper").clone();
                for l in 0..n {
                    src.by_layer.entry(l).or_default().push(b.clone());
                }
                src.all.push(b);
            }
        }
    }
    Ok(src)
}

/// The kind a copper key is.
fn copper_kind(k: &Key) -> &'static str {
    match k {
        Key::Pad { .. } | Key::PadDrill { .. } => "pad",
        Key::Track(_) => "track",
        Key::Via(..) | Key::ViaDrill(_) => "via",
        Key::Pour { .. } => "pour",
        Key::Graphic { .. } | Key::Drawing { .. } => "graphic",
        Key::Hole(_) => "hole",
    }
}

type Found = BTreeMap<(String, Option<String>), Near>;

/// Keeps the nearer of two findings of one (reference, layer).
fn keep(out: &mut Found, n: Near) {
    let key = (n.reference.clone(), n.layer.clone());
    match out.get(&key) {
        Some(old) if old.distance_nm <= n.distance_nm => {}
        _ => {
            out.insert(key, n);
        }
    }
}

/// Everything within `d` of `from` that `f` keeps, nearest first, then
/// by reference and layer.
pub fn within(
    c: &Connectivity,
    s: &BoardShapes,
    rules: Option<&super::rules::Rules>,
    from: &From,
    d: Nm,
    f: &Filter,
) -> Result<Vec<Near>> {
    if !(0..=NEAR_MAX_NM).contains(&d) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("--within is 0 to {} mm", NEAR_MAX_NM / 1_000_000),
        )
        .with("param", "within"));
    }
    for k in &f.kinds {
        if !KINDS.contains(&k.as_str()) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("--kind is one of {}, not {k}", KINDS.join(", ")),
            )
            .with("param", "kind"));
        }
    }
    let src = source(c, s, from)?;
    let mut out = Found::new();
    copper_near(c, &src, d, f, &mut out);
    plane_near(s, rules, &src, d, f, &mut out);
    let mut v: Vec<Near> = out.into_values().collect();
    v.sort_by(|a, b| {
        (a.distance_nm, &a.reference, &a.layer).cmp(&(b.distance_nm, &b.reference, &b.layer))
    });
    Ok(v)
}

fn copper_near(c: &Connectivity, src: &Source, d: Nm, f: &Filter, out: &mut Found) {
    let index = c.copper.bodies();
    for (&l, bodies) in &src.by_layer {
        let lname = c.built.layer_name(l).to_owned();
        if !f.layer(Some(&lname)) {
            continue;
        }
        for b in bodies {
            for hit in index.near_body(l, b, d) {
                let k = hit.key;
                if src.own_keys.contains(&k) {
                    continue;
                }
                let kind = copper_kind(&k);
                let reference = c.built.reference(&k);
                let net = c.built.layout.items.get(&k).and_then(|i| i.net.clone());
                if !f.kind(kind) || !f.net(net.as_deref()) || src.own_refs.contains(&reference) {
                    continue;
                }
                let Some(body) = index.body(&k) else {
                    continue;
                };
                let Some(x) = measure::distance(b, body) else {
                    continue;
                };
                keep(
                    out,
                    Near {
                        reference,
                        kind,
                        layer: Some(lname.clone()),
                        net,
                        distance_nm: x.nm,
                        exact: x.exact,
                        bound_nm: x.bound,
                        at: [x.a, x.b],
                        extra: Default::default(),
                    },
                );
            }
        }
    }
}

/// Whether `b`'s box comes within `d` of the box `q`.
fn reaches(q: &Rect, b: &Body, d: Nm) -> bool {
    b.bounds().is_some_and(|x| {
        x.min.x <= q.max.x + d
            && q.min.x <= x.max.x + d
            && x.min.y <= q.max.y + d
            && q.min.y <= x.max.y + d
    })
}

/// The box of every body.
fn bounds_of(bodies: &[Body]) -> Option<Rect> {
    bodies.iter().filter_map(Body::bounds).reduce(|a, b| Rect {
        min: Point::new(a.min.x.min(b.min.x), a.min.y.min(b.min.y)),
        max: Point::new(a.max.x.max(b.max.x), a.max.y.max(b.max.y)),
    })
}

/// The nearest of the source's bodies to `b`, when within `d`: an
/// uncertain distance (its bound reaching `d`) counts as within.
fn nearest(src: &[Body], b: &Body, d: Nm) -> Option<measure::Distance> {
    src.iter()
        .filter_map(|a| measure::distance(a, b))
        .filter(|x| x.nm - x.bound <= d)
        .min_by_key(|x| x.nm)
}

/// A shape off copper that a query may meet: its kind, reference, layer,
/// net, body and what else it says of itself.
type Cand = (
    &'static str,
    String,
    Option<String>,
    Option<String>,
    Body,
    serde_json::Map<String, Value>,
);

fn plane_near(
    s: &BoardShapes,
    rules: Option<&super::rules::Rules>,
    src: &Source,
    d: Nm,
    f: &Filter,
    out: &mut Found,
) {
    let Some(q) = bounds_of(&src.all) else {
        return;
    };
    let opts = BodyOptions::default();
    let mut cands: Vec<Cand> = Vec::new();
    if f.kind("hole") {
        for h in &s.holes {
            let reference = match h.of {
                super::shapes::HoleOf::Pad { .. } => format!("{}#hole", h.owner),
                _ => h.owner.clone(),
            };
            let mut extra = serde_json::Map::new();
            extra.insert("plated".into(), json!(h.plated));
            if let Some(r) = rules {
                extra.insert("clearance".into(), hole_clearance_json(s, r, h));
            }
            // A pad's or a via's net is on its copper, listed beside it.
            let net = match h.of {
                super::shapes::HoleOf::Hole(_) => hole_kind_net(s, h).1,
                _ => None,
            };
            cands.push(("hole", reference, None, net, h.shape.body(), extra));
        }
    }
    if f.kind("courtyard") {
        for ct in &s.courtyards {
            let layer = if ct.bottom {
                "courtyard.bottom"
            } else {
                "courtyard.top"
            };
            cands.push((
                "courtyard",
                ct.owner.clone(),
                Some(layer.into()),
                None,
                Body::of_shape(&ct.shape, &opts),
                Default::default(),
            ));
        }
    }
    if f.kind("designator") {
        for di in &s.designators {
            cands.push((
                "designator",
                format!("{}#designator", di.owner),
                Some(di.layer.clone()),
                None,
                Body::of_shape(&di.shape, &opts),
                Default::default(),
            ));
        }
    }
    if f.kind("silk") {
        for layer in ["silk.top", "silk.bottom"] {
            for (owner, shape) in s.layers.get(layer).into_iter().flatten() {
                cands.push((
                    "silk",
                    owner.clone(),
                    Some(layer.into()),
                    None,
                    Body::of_shape(shape, &opts),
                    Default::default(),
                ));
            }
        }
    }
    if f.kind("keepout") {
        for k in &s.keepouts {
            cands.push((
                "keepout",
                k.reference.clone(),
                Some("keepout".into()),
                None,
                Body::of_shape(&k.shape, &opts),
                rules.map(|r| keepout_extra(k, r)).unwrap_or_default(),
            ));
        }
    }
    if f.kind("mask") {
        for p in &s.pads {
            for (i, side) in ["mask.top", "mask.bottom"].into_iter().enumerate() {
                if let Some(m) = &p.mask[i] {
                    cands.push((
                        "mask",
                        format!("{}#mask", p.reference),
                        Some(side.into()),
                        p.net.clone(),
                        Body::of_shape(m, &opts),
                        Default::default(),
                    ));
                }
            }
        }
    }
    for (kind, reference, layer, net, body, extra) in cands {
        if src.own_refs.contains(&reference)
            || !f.layer(layer.as_deref())
            || !f.net(net.as_deref())
            || !reaches(&q, &body, d)
        {
            continue;
        }
        if let Some(x) = nearest(&src.all, &body, d) {
            keep(
                out,
                Near {
                    reference,
                    kind,
                    layer,
                    net,
                    distance_nm: x.nm,
                    exact: x.exact,
                    bound_nm: x.bound,
                    at: [x.a, x.b],
                    extra,
                },
            );
        }
    }
}

/// The overlaps `board overlaps` lists (ryueda 17.A), until stage 16
/// makes them rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlap {
    /// Silk (a designator or a footprint's art) on a pad's mask opening.
    SilkMask,
    /// A track over a part's courtyard, on its side, of a net the part
    /// has no pad on.
    TrackCourtyard,
    /// A via's disc on a pad's copper, on a layer both have.
    ViaPad,
    /// A track partly over a void in a neighbouring plane.
    TrackSplit,
}

impl Overlap {
    pub fn parse(text: &str) -> Result<Overlap> {
        Ok(match text {
            "silk-mask" => Overlap::SilkMask,
            "track-courtyard" => Overlap::TrackCourtyard,
            "via-pad" => Overlap::ViaPad,
            "track-split" => Overlap::TrackSplit,
            _ => {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "--kind is silk-mask, track-courtyard, via-pad or track-split, not {text}"
                    ),
                )
                .with("param", "kind"));
            }
        })
    }
}

/// Where two bodies touch (a nearest point), and whether that is
/// uncertain; `None` when they don't.
fn touching(a: &Body, b: &Body) -> Option<(Point, bool)> {
    match measure::touches(a, b) {
        measure::Verdict::No => None,
        v => {
            let at = measure::distance(a, b).map_or(Point::new(0, 0), |x| x.a);
            Some((at, v == measure::Verdict::Uncertain))
        }
    }
}

/// The overlaps of one kind, sorted by their references; `layer` keeps
/// one copper layer's (by index).
pub fn overlaps(
    c: &Connectivity,
    s: &BoardShapes,
    rules: &super::rules::Rules,
    kind: Overlap,
    layer: Option<usize>,
) -> Vec<Value> {
    let opts = BodyOptions::default();
    let n = s.n();
    let board = &c.built.board;
    let mut out = Vec::new();
    match kind {
        Overlap::SilkMask => {
            for (i, side) in ["top", "bottom"].into_iter().enumerate() {
                let outer = if i == 0 { 0 } else { n - 1 };
                if layer.is_some_and(|l| l != outer) {
                    continue;
                }
                let silk = format!("silk.{side}");
                let masks: Vec<(&str, Body)> = s
                    .pads
                    .iter()
                    .filter_map(|p| {
                        Some((
                            p.reference.as_str(),
                            Body::of_shape(p.mask[i].as_ref()?, &opts),
                        ))
                    })
                    .collect();
                for (owner, shape) in s.layers.get(&silk).into_iter().flatten() {
                    let a = Body::of_shape(shape, &opts);
                    for (pad, m) in &masks {
                        if let Some((at, uncertain)) = touching(&a, m) {
                            out.push(
                                json!({"a": owner, "b": format!("{pad}#mask"), "layer": silk,
                                            "at": [at.x, at.y], "uncertain": uncertain}),
                            );
                        }
                    }
                }
            }
        }
        Overlap::TrackCourtyard => {
            let mut nets_of: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
            for p in &s.pads {
                if let Some(net) = &p.net {
                    nets_of
                        .entry(p.occurrence.as_str())
                        .or_default()
                        .insert(net.as_str());
                }
            }
            for t in &s.tracks {
                let Some(l) = t.layer.index(n) else {
                    continue;
                };
                if (l != 0 && l + 1 != n) || layer.is_some_and(|x| x != l) {
                    continue;
                }
                let bottom = l + 1 == n && n > 1;
                let a = Body::of_shape(&t.shape, &opts);
                for ct in s.courtyards.iter().filter(|ct| ct.bottom == bottom) {
                    let own = nets_of
                        .get(ct.occurrence.as_str())
                        .is_some_and(|ns| ns.contains(t.net.as_str()));
                    if own {
                        continue;
                    }
                    if let Some((at, uncertain)) = touching(&a, &Body::of_shape(&ct.shape, &opts)) {
                        out.push(
                            json!({"a": format!("{board}:track/{}", t.id), "b": ct.owner,
                                        "layer": c.built.layer_name(l), "net": t.net,
                                        "at": [at.x, at.y], "uncertain": uncertain}),
                        );
                    }
                }
            }
        }
        Overlap::ViaPad => {
            for v in &s.vias {
                let a = Body::of_shape(&v.shape, &opts);
                for p in &s.pads {
                    let shared =
                        (v.from..=v.to).find(|&l| p.on(l, n) && layer.is_none_or(|x| x == l));
                    let Some(l) = shared else {
                        continue;
                    };
                    if let Some((at, uncertain)) = touching(&a, &Body::of_shape(&p.copper, &opts)) {
                        out.push(
                            json!({"a": format!("{board}:via/{}", v.id), "b": p.reference,
                                        "layer": c.built.layer_name(l),
                                        "same_net": p.net.as_deref() == Some(v.net.as_str()),
                                        "at": [at.x, at.y], "uncertain": uncertain}),
                        );
                    }
                }
            }
        }
        Overlap::TrackSplit => out = track_split(c, s, rules, layer),
    }
    out.sort_by(|x, y| {
        (x["a"].as_str(), x["b"].as_str(), x["layer"].as_str()).cmp(&(
            y["a"].as_str(),
            y["b"].as_str(),
            y["layer"].as_str(),
        ))
    });
    out
}

/// Tracks partly over a void in a neighbouring copper layer that holds a
/// pour: the share of the centreline off that layer's copper, when
/// neither none nor all of it (all of it is a track not over the plane).
fn track_split(
    c: &Connectivity,
    s: &BoardShapes,
    rules: &super::rules::Rules,
    layer: Option<usize>,
) -> Vec<Value> {
    let n = s.n();
    let planes: BTreeSet<usize> = s.pours.iter().map(|p| p.layer).collect();
    let mut out = Vec::new();
    for t in &s.tracks {
        let Some(l) = t.layer.index(n) else {
            continue;
        };
        if layer.is_some_and(|x| x != l) {
            continue;
        }
        let refs: Vec<usize> = [l.checked_sub(1), (l + 1 < n).then_some(l + 1)]
            .into_iter()
            .flatten()
            .filter(|r| planes.contains(r))
            .collect();
        for r in refs {
            let share = super::controlled::void_share(s, &c.built.layout, rules, t, r);
            if share > 0.0 && share < 1.0 {
                out.push(json!({
                    "a": format!("{}:track/{}", c.built.board, t.id),
                    "b": format!("{}:layer/{}", c.built.board, super::file::CopperLayer::at(r, n).short()),
                    "layer": c.built.layer_name(l),
                    "net": t.net,
                    "void_ppm": (share * 1_000_000.0).round() as i64,
                }));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    fn rules() -> crate::board::rules::Rules {
        crate::board::rules::Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            None,
            Default::default(),
        )
    }

    fn checked(
        s: crate::board::shapes::BoardShapes,
    ) -> (
        crate::board::connect::Connectivity,
        crate::board::shapes::BoardShapes,
    ) {
        let c = crate::board::connect::connect("b", &s);
        (c, s)
    }

    #[test]
    fn copper_near_a_point_by_exact_distance() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 4 * MM), (18 * MM, 4 * MM)],
        )
        .track(
            "t3",
            "c",
            CopperLayer::Bottom,
            250 * UM,
            &[(2 * MM, 3 * MM), (18 * MM, 3 * MM)],
        );
        let (c, s) = checked(s);
        let at = From::Point(Point::new(10 * MM, 3 * MM));
        let got = within(&c, &s, None, &at, MM, &Filter::default()).unwrap();
        let refs: Vec<(&str, i64)> = got
            .iter()
            .map(|n| (n.reference.as_str(), n.distance_nm))
            .collect();
        // The bottom track passes under the point.
        assert_eq!(
            refs,
            vec![
                ("b:track/t3", 0),
                ("b:track/t1", 875 * UM),
                ("b:track/t2", 875 * UM)
            ]
        );
        assert!(got.iter().all(|n| n.exact));
        assert_eq!(got[0].layer.as_deref(), Some("copper.bottom"));
        // A layer asked keeps that layer's copper only.
        let top = Filter {
            layers: ["top".to_owned()].into(),
            ..Filter::default()
        };
        assert_eq!(within(&c, &s, None, &at, MM, &top).unwrap().len(), 2);
        // A net asked keeps its copper only.
        let a = Filter {
            nets: ["a".to_owned()].into(),
            ..Filter::default()
        };
        assert_eq!(within(&c, &s, None, &at, MM, &a).unwrap().len(), 1);
    }

    #[test]
    fn copper_near_a_reference_leaves_the_reference_out_and_keeps_its_layers() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 3 * MM), (18 * MM, 3 * MM)],
        )
        .track(
            "t3",
            "c",
            CopperLayer::Bottom,
            250 * UM,
            &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)],
        );
        let (c, s) = checked(s);
        let got = within(
            &c,
            &s,
            None,
            &From::Ref("track/t1".into()),
            MM,
            &Filter::default(),
        )
        .unwrap();
        assert_eq!(
            got.iter().map(|n| n.reference.as_str()).collect::<Vec<_>>(),
            vec!["b:track/t2"]
        );
        assert_eq!(got[0].distance_nm, 750 * UM);
    }

    #[test]
    fn a_reach_past_the_cap_or_below_zero_is_refused() {
        let (c, s) = checked(board(20 * MM, 10 * MM));
        let p = From::Point(Point::new(MM, MM));
        assert_eq!(
            within(&c, &s, None, &p, -1, &Filter::default())
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
        assert_eq!(
            within(&c, &s, None, &p, NEAR_MAX_NM + 1, &Filter::default())
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
    }

    #[test]
    fn holes_courtyards_designators_and_mask_are_near_too() {
        let mut s = board(30 * MM, 20 * MM);
        s.smd("u1", "1", (10 * MM, 10 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 10 * MM), (3 * MM, 3 * MM), false)
            .designator("U1", (10 * MM, 13 * MM), "silk.top")
            .hole("h1", (14 * MM, 10 * MM), MM);
        let (c, s) = checked(s);
        let at = From::Point(Point::new(12 * MM, 10 * MM));
        let got = within(&c, &s, None, &at, 2 * MM, &Filter::default()).unwrap();
        let kinds: Vec<(&str, &str)> = got.iter().map(|n| (n.kind, n.reference.as_str())).collect();
        assert!(kinds.contains(&("courtyard", "b:u1")), "{kinds:?}");
        assert!(kinds.contains(&("hole", "b:hole/h1")), "{kinds:?}");
        assert!(kinds.contains(&("mask", "b:u1/1#mask")), "{kinds:?}");
        assert!(kinds.contains(&("pad", "b:u1/1")), "{kinds:?}");
        // The courtyard's edge is 0.5 mm from the point, the hole's 1.5 mm.
        let court = got.iter().find(|n| n.kind == "courtyard").unwrap();
        assert_eq!(court.distance_nm, 500 * UM);
        assert_eq!(court.layer.as_deref(), Some("courtyard.top"));
        let hole = got.iter().find(|n| n.kind == "hole").unwrap();
        assert_eq!(hole.distance_nm, 1_500 * UM);
        // Designators by kind: out of reach at 2 mm, in at 4 mm.
        let des = Filter {
            kinds: ["designator".to_owned()].into(),
            ..Filter::default()
        };
        assert!(within(&c, &s, None, &at, 2 * MM, &des).unwrap().is_empty());
        let des = within(&c, &s, None, &at, 4 * MM, &des).unwrap();
        assert_eq!(des[0].reference, "b:U1#designator");
        // A net filter keeps no bare hole or courtyard: they have no net.
        let a = Filter {
            nets: ["a".to_owned()].into(),
            ..Filter::default()
        };
        assert!(
            within(&c, &s, None, &at, 2 * MM, &a)
                .unwrap()
                .iter()
                .all(|n| n.net.as_deref() == Some("a"))
        );
    }

    /// A plated board hole says it is, with its net, and the clearance DRC
    /// judges it by, a hole rule of its net included (#2890).
    #[test]
    fn a_plated_board_hole_says_its_net_and_what_drc_asks() {
        for (ruled, want) in [(false, 200 * UM), (true, 500 * UM)] {
            let file = ruled.then(|| {
                serde_json::from_value(json!({"format": 3, "kind": "ryueda.board-rules",
                    "scoped": {"h": {"priority": 0, "scope": {"net": "a"},
                        "set": {"hole_clearance_nm": 500_000}}}}))
                .unwrap()
            });
            let rules = crate::board::rules::Rules::from_parts(
                std::sync::Arc::new(crate::board::preset::JLC_2L),
                file,
                Default::default(),
            );
            // A track's edge `want` less 1 um from the hole's wall.
            let mut s = board(30 * MM, 20 * MM);
            let y = 10 * MM + 400 * UM + want - UM + 100 * UM;
            s.plated_hole("h1", (10 * MM, 10 * MM), 800 * UM, 820 * UM, Some("a"))
                .hole("h2", (20 * MM, 10 * MM), 800 * UM)
                .track(
                    "t1",
                    "b",
                    CopperLayer::Top,
                    200 * UM,
                    &[(8 * MM, y), (12 * MM, y)],
                );
            let (c, s) = checked(s);
            let near = |x: i64, f: &Filter| {
                let at = From::Point(Point::new(x, 10 * MM));
                let got = within(&c, &s, Some(&rules), &at, MM, f).unwrap();
                let hole = got.iter().find(|n| n.kind == "hole").unwrap();
                hole.to_json()
            };
            let hole = near(10 * MM, &Filter::default());
            assert_eq!(hole["plated"], true, "{hole}");
            assert_eq!(hole["net"], "a", "{hole}");
            let drc =
                crate::board::drc::hole_clearance(&c, &s, &rules, crate::board::drc::Scope::All);
            assert_eq!(drc.len(), 1, "{drc:?}");
            assert_eq!(hole["clearance"]["value_nm"], drc[0].details["rule_nm"]);
            assert_eq!(hole["clearance"]["value_nm"], want);
            // One net's things include its hole.
            let a = Filter {
                nets: ["a".to_owned()].into(),
                ..Filter::default()
            };
            assert_eq!(near(10 * MM, &a), hole);
            let bare = near(20 * MM, &Filter::default());
            assert_eq!(bare["plated"], false, "{bare}");
            assert_eq!(bare.get("net"), None, "{bare}");
        }
    }

    #[test]
    fn overlaps_name_silk_on_mask_foreign_tracks_and_vias_on_pads() {
        let mut s = board(30 * MM, 20 * MM);
        s.smd("u1", "1", (10 * MM, 10 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 10 * MM), (4 * MM, 4 * MM), false)
            .designator("U1", (10 * MM, 10 * MM), "silk.top")
            .track(
                "t1",
                "b",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 11 * MM), (15 * MM, 11 * MM)],
            )
            .track(
                "t2",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(10 * MM, 10 * MM), (10 * MM, 15 * MM)],
            )
            .via("v1", "a", (10 * MM + 300 * UM, 10 * MM), 300 * UM, 600 * UM);
        // The designator's strokes also go onto the silk layer, as the
        // board's shapes put them.
        let des = s.designators[0].shape.clone();
        s.layers
            .entry("silk.top".into())
            .or_default()
            .push(("b:U1".into(), std::sync::Arc::new(des)));
        let (c, s) = checked(s);
        let silk = overlaps(&c, &s, &rules(), Overlap::SilkMask, None);
        assert_eq!(silk[0]["a"], "b:U1", "{silk:?}");
        assert_eq!(silk[0]["b"], "b:u1/1#mask");
        let tc = overlaps(&c, &s, &rules(), Overlap::TrackCourtyard, None);
        // t1 (net b) crosses u1's courtyard; t2 (net a) is u1's own.
        assert_eq!(tc.len(), 1, "{tc:?}");
        assert_eq!(tc[0]["a"], "b:track/t1");
        assert_eq!(tc[0]["b"], "b:u1");
        let vp = overlaps(&c, &s, &rules(), Overlap::ViaPad, None);
        assert_eq!(vp.len(), 1, "{vp:?}");
        assert_eq!(
            (
                vp[0]["a"].as_str(),
                vp[0]["b"].as_str(),
                vp[0]["same_net"].as_bool()
            ),
            (Some("b:via/v1"), Some("b:u1/1"), Some(true))
        );
        assert_eq!(
            Overlap::parse("bogus").unwrap_err().code,
            Code::InvalidParam
        );
    }

    #[test]
    fn a_board_without_planes_has_no_split_crossings() {
        let mut s = board(30 * MM, 20 * MM);
        s.track(
            "t1",
            "b",
            CopperLayer::Top,
            200 * UM,
            &[(5 * MM, 11 * MM), (15 * MM, 11 * MM)],
        );
        let (c, s) = checked(s);
        assert!(overlaps(&c, &s, &rules(), Overlap::TrackSplit, None).is_empty());
    }
}
