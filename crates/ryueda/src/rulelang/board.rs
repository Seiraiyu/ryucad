//! The board rules judged on a board (ryueda 16.I): each rule's subjects by
//! its `select`, which asks what a rule's scope asks, and each requirement
//! by the measure its built-in cousin uses. A comparison the shapes' bounds
//! can't settle is a finding, `uncertain: true`.

use super::layers::Effective;
use super::require::{
    Axis, DistanceBy, Edge, OnSide, Reads, ReadsFrom, Require, bound_nm, other_kind,
};
use super::rule;
use crate::board::connect::Connectivity;
use crate::board::drc::{Dirty, DirtyRefs};
use crate::board::file::EdgeSide;
use crate::board::lint::routing;
use crate::board::lint::scoped::Subjects;
use crate::board::load::BoardFiles;
use crate::board::occ::Occ;
use crate::board::rules::Rules;
use crate::board::shapes::BoardShapes;
use crate::board::stackup::Stackup;
use crate::footprint::Shape as Drawn;
use crate::query::{Kind, Query, Subject};
use rayon::prelude::*;
use ryu_board::geom::{Point, Rect};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

/// What a rule judges on: a board as checked.
pub(crate) struct Board<'a, 's> {
    pub id: &'a str,
    pub files: &'a BoardFiles,
    pub occs: &'a [Occ<'a>],
    pub shapes: &'a BoardShapes,
    pub conn: &'a Connectivity,
    pub rules: &'a Rules,
    pub stackup: &'a Stackup,
    pub subjects: &'a Subjects<'s>,
}

/// One rule's finding on one thing, before its board lint finding is made.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hit {
    /// What it is about, `<board>:R1`; none for one on the rule itself.
    pub on: Option<String>,
    /// What it says, after the rule's `what`.
    pub said: String,
    pub measured: i64,
    pub limit: i64,
    pub unit: &'static str,
    /// Whether less is worse: a waiver of it no longer holds then.
    pub least: bool,
    pub more: Value,
}

/// A thing a rule may select.
struct Item<'a> {
    reference: String,
    centre: Point,
    bounds: Rect,
    /// Its side, where it has one.
    bottom: Option<bool>,
    /// The copper layers it is on, by index.
    layers: Vec<usize>,
    /// Its angle: a part's turn, or a text's reading.
    mdeg: i64,
    /// A text's height.
    height: i64,
    facts: Subject<'a>,
    /// The library a part (or its pad or designator) came from.
    of: &'a [String],
    /// Its shapes to measure: on a copper layer, or on none.
    bodies: OnceLock<Vec<(Option<usize>, Body)>>,
}

/// The kinds, each made once for every rule that selects of it.
struct Items<'a, 's> {
    b: &'a Board<'a, 's>,
    labels: &'a BTreeMap<&'a str, &'a crate::board::rules::PartFacts>,
    refs: &'a Refs,
    parts: OnceLock<Vec<Item<'a>>>,
    tracks: OnceLock<Vec<Item<'a>>>,
    vias: OnceLock<Vec<Item<'a>>>,
    pads: OnceLock<Vec<Item<'a>>>,
    pours: OnceLock<Vec<Item<'a>>>,
    silk: OnceLock<Vec<Item<'a>>>,
    texts: OnceLock<Vec<Item<'a>>>,
    nets: OnceLock<Vec<Item<'a>>>,
}

/// The references the facts are read by, made before them.
struct Refs {
    parts: Vec<String>,
    tracks: Vec<String>,
    vias: Vec<String>,
    pours: Vec<String>,
}

impl Refs {
    fn of(b: &Board<'_, '_>) -> Refs {
        let s = b.shapes;
        let all = |kind: &str, ids: Vec<&str>| {
            (ids.into_iter())
                .map(|id| format!("{}:{kind}{id}", b.id))
                .collect()
        };
        Refs {
            parts: all("", b.occs.iter().map(|o| o.label()).collect()),
            tracks: all("track/", s.tracks.iter().map(|t| t.id.as_str()).collect()),
            vias: all("via/", s.vias.iter().map(|v| v.id.as_str()).collect()),
            pours: all("pour/", s.pours.iter().map(|p| p.id.as_str()).collect()),
        }
    }
}

fn mid(b: &Rect) -> Point {
    Point::new((b.min.x + b.max.x) / 2, (b.min.y + b.max.y) / 2)
}

fn dot(p: Point) -> Rect {
    Rect { min: p, max: p }
}

/// A thing with no side, layer, angle or library of its own yet.
fn item<'a>(reference: String, bounds: Rect, facts: Subject<'a>) -> Item<'a> {
    Item {
        reference,
        centre: mid(&bounds),
        bounds,
        bottom: None,
        layers: Vec::new(),
        mdeg: 0,
        height: 0,
        facts,
        of: &[],
        bodies: OnceLock::new(),
    }
}

impl<'a, 's> Items<'a, 's> {
    fn new(
        b: &'a Board<'a, 's>,
        refs: &'a Refs,
        labels: &'a BTreeMap<&'a str, &'a crate::board::rules::PartFacts>,
    ) -> Items<'a, 's> {
        Items {
            b,
            labels,
            refs,
            parts: OnceLock::new(),
            tracks: OnceLock::new(),
            vias: OnceLock::new(),
            pads: OnceLock::new(),
            pours: OnceLock::new(),
            silk: OnceLock::new(),
            texts: OnceLock::new(),
            nets: OnceLock::new(),
        }
    }

    fn of(&self, kind: Kind) -> &[Item<'a>] {
        match kind {
            Kind::Part => self.parts.get_or_init(|| self.parts()),
            Kind::Track => self.tracks.get_or_init(|| self.tracks()),
            Kind::Via => self.vias.get_or_init(|| self.vias()),
            Kind::Pad | Kind::SmdPad | Kind::ThPad => self.pads.get_or_init(|| self.pads()),
            Kind::Pour | Kind::Plane => self.pours.get_or_init(|| self.pours()),
            Kind::Silk => self.silk.get_or_init(|| self.silk()),
            Kind::Text => self.texts.get_or_init(|| self.texts()),
            Kind::Net => self.nets.get_or_init(|| self.nets()),
            _ => &[],
        }
    }

    fn parts(&self) -> Vec<Item<'a>> {
        let s = self.b.shapes;
        let yards: BTreeMap<&str, &crate::board::shapes::CourtyardInfo> =
            s.courtyards.iter().map(|c| (c.owner.as_str(), c)).collect();
        ((self.b.occs.iter()).zip(&self.refs.parts))
            .filter_map(|(o, r)| {
                let p = self
                    .b
                    .files
                    .placements
                    .get(&o.reference)?
                    .item
                    .as_ref()
                    .ok()?;
                let mut facts = self.b.subjects.part(r);
                facts.kind = Some(Kind::Part);
                // A part with no courtyard is where its pads are.
                let bounds = match yards.get(r.as_str()) {
                    Some(c) => c.shape.bounds(),
                    None => (s.pads.iter())
                        .filter(|p| p.occurrence == o.reference && p.hole.is_none())
                        .filter_map(|p| p.copper.bounds())
                        .reduce(Rect::union),
                };
                let at = Point::new(p.at[0], p.at[1]);
                Some(Item {
                    bottom: Some(!p.side.is_top()),
                    mdeg: p.rotation_mdeg.rem_euclid(360_000),
                    of: &o.libraries,
                    ..item(r.clone(), bounds.unwrap_or(dot(at)), facts)
                })
            })
            .collect()
    }

    fn tracks(&self) -> Vec<Item<'a>> {
        let s = self.b.shapes;
        (s.tracks.iter().zip(&self.refs.tracks))
            .filter_map(|(t, r)| {
                Some(Item {
                    layers: vec![t.layer.index(s.n())?],
                    ..item(r.clone(), t.shape.bounds()?, self.b.subjects.object(r)?)
                })
            })
            .collect()
    }

    fn vias(&self) -> Vec<Item<'a>> {
        (self.b.shapes.vias.iter().zip(&self.refs.vias))
            .filter_map(|(v, r)| {
                Some(Item {
                    centre: v.at,
                    layers: (v.from..=v.to).collect(),
                    ..item(r.clone(), v.shape.bounds()?, self.b.subjects.object(r)?)
                })
            })
            .collect()
    }

    fn pads(&self) -> Vec<Item<'a>> {
        let s = self.b.shapes;
        let libraries: BTreeMap<&str, &[String]> = (self.b.occs.iter())
            .map(|o| (o.reference.as_str(), o.libraries.as_slice()))
            .collect();
        (s.pads.iter())
            .filter(|p| p.hole.is_none())
            .filter_map(|p| {
                Some(Item {
                    centre: p.at,
                    layers: (p.layers.iter().enumerate())
                        .filter(|(_, c)| c.is_some())
                        .map(|(l, _)| l)
                        .collect(),
                    of: libraries.get(p.occurrence.as_str()).copied().unwrap_or(&[]),
                    ..item(
                        p.reference.clone(),
                        p.copper.bounds()?,
                        self.b.rules.subject_pad(p),
                    )
                })
            })
            .collect()
    }

    fn pours(&self) -> Vec<Item<'a>> {
        (self.b.shapes.pours.iter().zip(&self.refs.pours))
            .filter_map(|(p, r)| {
                let bounds = p
                    .regions
                    .iter()
                    .filter_map(|x| x.bounds())
                    .reduce(Rect::union)?;
                Some(Item {
                    layers: vec![p.layer],
                    ..item(r.clone(), bounds, self.b.subjects.object(r)?)
                })
            })
            .collect()
    }

    fn silk(&self) -> Vec<Item<'a>> {
        let libraries: BTreeMap<&str, &[String]> = (self.b.occs.iter())
            .map(|o| (o.reference.as_str(), o.libraries.as_slice()))
            .collect();
        (self.b.shapes.designators.iter())
            .filter_map(|d| {
                let facts =
                    (self.b.rules).subject_part(&d.owner, Kind::Silk, &d.layer, self.labels);
                Some(Item {
                    bottom: Some(d.bottom),
                    mdeg: d.reading_mdeg,
                    height: d.height_nm,
                    of: libraries.get(d.occurrence.as_str()).copied().unwrap_or(&[]),
                    ..item(d.owner.clone(), d.shape.bounds()?, facts)
                })
            })
            .collect()
    }

    /// The board's own texts, on any layer, read from the side they read
    /// from.
    fn texts(&self) -> Vec<Item<'a>> {
        (self.b.files.drawings.iter())
            .filter_map(|(id, d)| {
                let g = d.item.as_ref().ok()?;
                let Drawn::Text {
                    rotation_mdeg,
                    size_nm,
                    hidden: false,
                    ..
                } = &g.shape
                else {
                    return None;
                };
                let (shape, _) = crate::board::drawing::shape(g)?;
                let reference = format!("{}:drawing/{id}", self.b.id);
                let mut facts = self.b.rules.subject_net(None);
                facts.kind = Some(Kind::Text);
                facts.layer = g.layer.split('.').nth(1);
                self.b.rules.in_rooms(&mut facts, &reference);
                Some(Item {
                    bottom: Some(g.layer.ends_with(".bottom")),
                    mdeg: rotation_mdeg.rem_euclid(360_000),
                    height: size_nm[1],
                    ..item(reference, shape.bounds()?, facts)
                })
            })
            .collect()
    }

    /// Every net with a pad.
    fn nets(&self) -> Vec<Item<'a>> {
        let all: BTreeSet<&str> = (self.b.shapes.pads.iter())
            .filter_map(|p| p.net.as_deref())
            .collect();
        (all.into_iter())
            .map(|n| {
                let mut facts = self.b.subjects.net(n);
                facts.kind = Some(Kind::Net);
                let r = format!("{}:net:{n}", self.b.id);
                item(r, dot(Point::new(0, 0)), facts)
            })
            .collect()
    }

    /// The things of `kind` that `q` surely selects.
    fn selected(&self, kind: Kind, q: &Query) -> Vec<&Item<'a>> {
        (self.of(kind).iter())
            .filter(|i| i.facts.kind.is_some_and(|k| kind.takes(k)) && q.matches(&i.facts))
            .collect()
    }

    /// What `board measure` measures of an item: a part's courtyard (its
    /// pads' copper without one), another's copper on each of its layers.
    fn bodies<'i>(&self, i: &'i Item<'_>) -> &'i [(Option<usize>, Body)] {
        i.bodies.get_or_init(|| {
            let s = self.b.shapes;
            if i.facts.kind == Some(Kind::Part) {
                let occ = self
                    .b
                    .occs
                    .iter()
                    .zip(&self.refs.parts)
                    .find(|(_, r)| **r == i.reference);
                let shape = crate::board::place::part_body_shape(
                    s,
                    &i.reference,
                    occ.map_or("", |(o, _)| o.reference.as_str()),
                );
                return vec![(None, Body::of_shape(&shape, &BodyOptions::default()))];
            }
            let built = &self.b.conn.built;
            (built.keys_named(&i.reference))
                .filter_map(|k| Some((k, built.layout.items.get(k)?.layer)))
                .flat_map(|(k, l)| {
                    (self.b.conn.copper.piece_bodies(k).into_iter()).map(move |(_, b)| (Some(l), b))
                })
                .collect()
        })
    }
}

/// The least distance between two things, and each pair of bodies that
/// near; `None` where they share no layer, as `board measure` says.
fn between<'b>(
    a: &'b [(Option<usize>, Body)],
    b: &'b [(Option<usize>, Body)],
) -> Option<(i64, Vec<(&'b Body, &'b Body)>)> {
    let mut best: Option<(i64, Vec<(&Body, &Body)>)> = None;
    for (la, x) in a {
        for (lb, y) in b {
            if let (Some(p), Some(q)) = (la, lb)
                && p != q
            {
                continue;
            }
            let Some(d) = measure::distance(x, y) else {
                continue;
            };
            match &mut best {
                Some((n, v)) if *n == d.nm => v.push((x, y)),
                Some((n, _)) if *n < d.nm => {}
                _ => best = Some((d.nm, vec![(x, y)])),
            }
        }
    }
    best
}

/// How far apart two spans of one axis are.
fn apart(a0: i64, a1: i64, b0: i64, b1: i64) -> i64 {
    (b0 - a1).max(a0 - b1).max(0)
}

fn square(x: i64) -> i128 {
    i128::from(x) * i128::from(x)
}

/// Another query's things, in order of their boxes' left sides, so the
/// nearest to a point is found without measuring every one.
struct Others<'a> {
    all: Vec<&'a Item<'a>>,
    widest: i64,
}

/// The nearest other thing and how near: its distance, and what decides a
/// comparison exactly.
struct Near<'a> {
    item: &'a Item<'a>,
    nm: i64,
    /// The bodies that near, or the centres' squared distance.
    by: Exact<'a>,
}

enum Exact<'a> {
    Bodies(Vec<(&'a Body, &'a Body)>),
    Squared(i128),
}

impl Near<'_> {
    fn under(&self, d: i64) -> Verdict {
        match &self.by {
            Exact::Bodies(v) => any(v.iter().map(|(a, b)| measure::closer(a, b, d))),
            Exact::Squared(q) => sure(*q < square(d)),
        }
    }

    fn within(&self, d: i64) -> Verdict {
        match &self.by {
            Exact::Bodies(v) => any(v.iter().map(|(a, b)| measure::within(a, b, d))),
            Exact::Squared(q) => sure(*q <= square(d)),
        }
    }
}

fn sure(b: bool) -> Verdict {
    if b { Verdict::Yes } else { Verdict::No }
}

/// Whether any of them holds.
fn any(v: impl Iterator<Item = Verdict>) -> Verdict {
    let mut out = Verdict::No;
    for x in v {
        match x {
            Verdict::Yes => return Verdict::Yes,
            Verdict::Uncertain => out = Verdict::Uncertain,
            Verdict::No => {}
        }
    }
    out
}

impl<'a> Others<'a> {
    fn new(mut all: Vec<&'a Item<'a>>) -> Others<'a> {
        all.sort_by(|a, b| {
            (a.bounds.min.x.cmp(&b.bounds.min.x)).then_with(|| a.reference.cmp(&b.reference))
        });
        let widest = (all.iter().map(|i| i.bounds.max.x - i.bounds.min.x))
            .max()
            .unwrap_or(0);
        Others { all, widest }
    }

    /// The nearest to `me` but itself, ties to the lower reference.
    fn nearest(&self, items: &Items<'_, '_>, me: &'a Item<'a>, by: DistanceBy) -> Option<Near<'a>> {
        // Boxes hold their centres, so their gap bounds either distance.
        let m = &me.bounds;
        let from = self.all.partition_point(|o| o.bounds.min.x < m.min.x);
        let (mut up, mut down) = (from, from);
        let mut best: Option<Near<'a>> = None;
        loop {
            // The next to the right, and to the left, and how near each
            // side can still be.
            let right = self.all.get(up).map(|o| (o.bounds.min.x - m.max.x).max(0));
            let left = (down > 0)
                .then(|| (m.min.x - self.all[down - 1].bounds.min.x - self.widest).max(0));
            let (k, least) = match (right, left) {
                (Some(r), Some(l)) if r <= l => (up, r),
                (Some(r), None) => (up, r),
                (_, Some(l)) => (down - 1, l),
                (None, None) => break,
            };
            // A nanometre more: distances are rounded.
            if best.as_ref().is_some_and(|b| least > b.nm + 1) {
                break;
            }
            if k == up {
                up += 1;
            } else {
                down -= 1;
            }
            let o = self.all[k];
            if o.reference == me.reference {
                continue;
            }
            let b = &o.bounds;
            let gap = square(apart(m.min.x, m.max.x, b.min.x, b.max.x))
                + square(apart(m.min.y, m.max.y, b.min.y, b.max.y));
            if best.as_ref().is_some_and(|b| gap > square(b.nm + 1)) {
                continue;
            }
            let near = match by {
                DistanceBy::Centre => {
                    let q = square(o.centre.x - me.centre.x) + square(o.centre.y - me.centre.y);
                    Near {
                        item: o,
                        nm: (ryu_math::sqrt(q as f64) + 0.5) as i64,
                        by: Exact::Squared(q),
                    }
                }
                DistanceBy::Edge => {
                    let Some((nm, v)) = between(items.bodies(me), items.bodies(o)) else {
                        continue;
                    };
                    Near {
                        item: o,
                        nm,
                        by: Exact::Bodies(v),
                    }
                }
            };
            let nearer = best.as_ref().is_none_or(|b| {
                (near.nm.cmp(&b.nm))
                    .then_with(|| match (&near.by, &b.by) {
                        (Exact::Squared(p), Exact::Squared(q)) => p.cmp(q),
                        _ => std::cmp::Ordering::Equal,
                    })
                    .then_with(|| near.item.reference.cmp(&b.item.reference))
                    .is_lt()
            });
            if nearer {
                best = Some(near);
            }
        }
        best
    }
}

/// What stands of a rule's last findings after an edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stands {
    /// All: the edit touched nothing the rule selects or measures to.
    All,
    /// Those on what the edit left alone: its other things are judged again.
    Rest,
    /// None: the rule is judged whole.
    None,
}

/// What an edit changed, as board rules ask it: which kinds of thing, and
/// each thing by its reference or its net.
pub(crate) struct Edited<'a> {
    dirty: &'a Dirty,
    refs: DirtyRefs<'a>,
    /// The parts, by their place in [`Board::occs`].
    parts: Vec<usize>,
    kinds: BTreeSet<&'static str>,
}

impl<'a> Edited<'a> {
    pub(crate) fn new(b: &Board<'_, '_>, dirty: &'a Dirty) -> Edited<'a> {
        let mut by: HashMap<&str, Vec<usize>> = HashMap::new();
        for (k, o) in b.occs.iter().enumerate() {
            by.entry(o.label()).or_default().push(k);
        }
        let (mut parts, mut kinds) = (Vec::new(), BTreeSet::new());
        let names = (dirty.refs.iter()).filter_map(|r| r.strip_prefix(b.id)?.strip_prefix(':'));
        for r in names {
            let r = r.split_once('#').map_or(r, |(a, _)| a);
            if let Some(of) = by.get(r) {
                parts.extend(of);
            }
            let known = ["track", "via", "pour", "drawing", "hole", "keepout", "room"];
            let kind = r.split_once('/').map(|(k, _)| k);
            match kind.and_then(|k| known.into_iter().find(|x| *x == k)) {
                // A part may be called so, and its pads then.
                Some(k) if !by.contains_key(k) => kinds.insert(k),
                Some(k) => kinds.insert(k) | kinds.insert("pad"),
                None => kinds.insert("pad"),
            };
        }
        Edited {
            dirty,
            refs: DirtyRefs::new(dirty),
            parts,
            kinds,
        }
    }

    /// Whether some thing of `kind` may have changed.
    fn touched(&self, kind: Kind) -> bool {
        match kind {
            Kind::Part => !self.parts.is_empty(),
            Kind::Silk => !self.parts.is_empty() || self.kinds.contains("drawing"),
            Kind::Track => self.kinds.contains("track"),
            Kind::Via => self.kinds.contains("via"),
            Kind::Pad | Kind::SmdPad | Kind::ThPad => self.kinds.contains("pad"),
            Kind::Pour | Kind::Plane => self.kinds.contains("pour"),
            Kind::Text => self.kinds.contains("drawing"),
            Kind::Net => !self.dirty.nets.is_empty(),
            _ => true,
        }
    }

    /// Whether what `q` selects, or where any of it is, may have changed.
    fn moves(&self, b: &Board, refs: &Refs, q: &Query) -> bool {
        let kind = other_kind(q);
        if kind != Kind::Part {
            return self.touched(kind);
        }
        // What an edit changes of a part is where it is: a query that asks
        // only what it is selects it now if it did before.
        let mut fixed = true;
        q.walk("", &mut |_, t| {
            fixed &= matches!(
                t,
                Query::Kind(_)
                    | Query::All(_)
                    | Query::Any(_)
                    | Query::Not(_)
                    | Query::Everything(_)
                    | Query::Part(_)
                    | Query::Footprint(_)
                    | Query::Category(_)
                    | Query::PartClass(_)
            );
        });
        self.parts.iter().any(|k| {
            !fixed || {
                let mut facts = b.subjects.part(&refs.parts[*k]);
                facts.kind = Some(Kind::Part);
                q.matches(&facts)
            }
        })
    }

    /// What stands of `e`'s last findings.
    fn stands(&self, b: &Board, refs: &Refs, e: &Effective) -> Stands {
        let Some(kind) = rule::kind_of(&e.rule.select) else {
            return Stands::None;
        };
        let other = match &e.rule.require {
            Require::Distance { of, .. } => Some(of),
            Require::OnSide(OnSide::SameAs(q)) => Some(q),
            Require::LinedUp { with, .. } => Some(with),
            // The net's pours too, whose nets no edit names.
            Require::Vias {
                per: super::require::Per::Connection,
                ..
            } => return Stands::None,
            Require::OnLayers(_) if kind == Kind::Net => return Stands::None,
            // The thing alone, or its net's own copper.
            Require::Rotation(_)
            | Require::OnSide(_)
            | Require::BoardEdge { .. }
            | Require::OnLayers(_)
            | Require::Reads(_)
            | Require::TextHeight { .. }
            | Require::Vias { .. }
            | Require::LengthRatio { .. }
            | Require::Corners { .. } => None,
            // One that hasn't said what it reads.
            _ => return Stands::None,
        };
        if other.is_some_and(|q| self.moves(b, refs, q)) {
            Stands::None
        } else if self.touched(kind) {
            Stands::Rest
        } else {
            Stands::All
        }
    }

    /// Whether the thing a reference names may have changed.
    pub(crate) fn changed(&self, board: &str, reference: &str) -> bool {
        let net = (reference.strip_prefix(board)).and_then(|r| r.strip_prefix(":net:"));
        match net {
            Some(n) => self.dirty.nets.contains(n),
            None => self.refs.reference(reference),
        }
    }
}

/// Every board rule's findings, in the rules' order and each one's things'.
/// After an edit, those its changes ask for again alone, and what stands of
/// each rule's last.
pub(crate) fn judge(
    b: &Board,
    rules: &[&Effective],
    edit: Option<&Edited>,
) -> (Vec<(usize, Hit)>, Vec<Stands>) {
    if rules.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let (refs, labels) = (Refs::of(b), b.rules.labels());
    let items = Items::new(b, &refs, &labels);
    let stands: Vec<Stands> = (rules.iter())
        .map(|e| edit.map_or(Stands::None, |d| d.stands(b, &refs, e)))
        .collect();
    let hits = (rules.par_iter().zip(&stands).enumerate())
        .filter(|(_, (_, s))| **s != Stands::All)
        .flat_map_iter(|(k, (e, s))| {
            let only = edit.filter(|_| *s == Stands::Rest);
            one(&items, e, only).into_iter().map(move |h| (k, h))
        })
        .collect();
    (hits, stands)
}

fn mm(nm: i64) -> String {
    crate::textconv::mm(nm)
}

/// An angle as it is written.
fn degrees(mdeg: i64) -> String {
    if mdeg % 1000 == 0 {
        return format!("{}°", mdeg / 1000);
    }
    let t = format!("{}.{:03}", mdeg / 1000, mdeg % 1000);
    format!("{}°", t.trim_end_matches('0'))
}

/// `e`'s findings on the board, or on what an edit changed of it.
fn one(items: &Items, e: &Effective, only: Option<&Edited>) -> Vec<Hit> {
    let Some(kind) = rule::kind_of(&e.rule.select).filter(|_| e.rule.board()) else {
        return Vec::new();
    };
    let mut of = items.selected(kind, &e.rule.select);
    // A library's rule judges only its own parts.
    if let super::layers::Layer::Library(alias) = &e.layer {
        of.retain(|i| i.of.contains(alias));
    }
    if of.is_empty() {
        return Vec::new();
    }
    if let Some(d) = only {
        of.retain(|i| d.changed(items.b.id, &i.reference));
    }
    let others = |q: &Query| Others::new(items.selected(other_kind(q), q));
    // A query that selects nothing says so once, never a silent pass.
    let nothing = |key: &str| {
        vec![Hit {
            on: None,
            said: format!("nothing on the board is what its `{key}` selects"),
            measured: 0,
            limit: 1,
            unit: "count",
            least: true,
            more: json!({"selects_nothing": key}),
        }]
    };
    match &e.rule.require {
        Require::Distance {
            of: q,
            min,
            max,
            by,
        } => {
            let others = others(q);
            if others.all.is_empty() {
                return nothing("of");
            }
            let [min, max] = [min, max].map(|t| t.as_deref().and_then(bound_nm));
            (of.par_iter())
                .flat_map_iter(|i| {
                    let near = others.nearest(items, i, *by);
                    distance(i, near, min, max, &others)
                })
                .collect()
        }
        Require::Rotation(all) => {
            let all: Vec<i64> = all.iter().filter_map(super::require::Angle::mdeg).collect();
            let said: Vec<String> = all.iter().map(|m| degrees(*m)).collect();
            (of.iter())
                .filter(|i| !all.contains(&i.mdeg))
                .map(|i| Hit {
                    said: format!("is at {}, not {}", degrees(i.mdeg), said.join(" or ")),
                    measured: i.mdeg,
                    limit: nearest_angle(&all, i.mdeg),
                    unit: "mdeg",
                    least: false,
                    ..on(i, json!({"allowed_mdeg": all}))
                })
                .collect()
        }
        Require::OnSide(side) => {
            let word = |b: bool| if b { "bottom" } else { "top" };
            let others = match side {
                OnSide::SameAs(q) => Some(others(q)),
                _ => None,
            };
            if others.as_ref().is_some_and(|o| o.all.is_empty()) {
                return nothing("same_as");
            }
            (of.iter())
                .filter_map(|i| {
                    let mine = i.bottom?;
                    let (want, by) = match (side, &others) {
                        (OnSide::Top, _) => (false, None),
                        (OnSide::Bottom, _) => (true, None),
                        (_, Some(o)) => {
                            let n = o.nearest(items, i, DistanceBy::Centre)?.item;
                            (n.bottom?, Some(n))
                        }
                        _ => return None,
                    };
                    let than = by.map_or(String::new(), |n| {
                        format!(", where {} is", short(&n.reference))
                    });
                    (mine != want).then(|| Hit {
                        said: format!("is on the {}, not the {}{than}", word(mine), word(want)),
                        measured: 1,
                        limit: 0,
                        unit: "count",
                        least: false,
                        ..on(
                            i,
                            json!({"side": word(mine), "wanted": word(want),
                                       "nearest": by.map(|n| &n.reference)}),
                        )
                    })
                })
                .collect()
        }
        Require::LinedUp { with, axis, within } => {
            let others = others(with);
            if others.all.is_empty() {
                return nothing("with");
            }
            let within = bound_nm(within).unwrap_or(0);
            (of.iter())
                .filter_map(|i| {
                    let n = others.nearest(items, i, DistanceBy::Centre)?.item;
                    let off = match axis {
                        Axis::X => (i.centre.y - n.centre.y).abs(),
                        Axis::Y => (i.centre.x - n.centre.x).abs(),
                    };
                    (off > within).then(|| Hit {
                        said: format!(
                            "is {} off the line of {}, past {}",
                            mm(off),
                            short(&n.reference),
                            mm(within)
                        ),
                        measured: off,
                        limit: within,
                        unit: "nm",
                        least: false,
                        ..on(i, json!({"nearest": n.reference}))
                    })
                })
                .collect()
        }
        Require::BoardEdge { min, max, edge } => {
            let [min, max] = [min, max].map(|t| t.as_deref().and_then(bound_nm));
            let edges = [(
                None,
                Body::of_shape(&items.b.shapes.edges, &BodyOptions::default()),
            )];
            let outline = items.b.shapes.outline.bounds();
            (of.par_iter())
                .filter_map(|i| edge_of(items, i, min, max, *edge, &edges, outline))
                .collect()
        }
        Require::OnLayers(allowed) => {
            let names = &items.b.rules.layer_names;
            let ok: Vec<bool> = names.iter().map(|n| allowed.contains(n)).collect();
            let mut on_nets: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
            if kind == Kind::Net {
                let s = items.b.shapes;
                let tracks =
                    (s.tracks.iter()).filter_map(|t| Some((t.net.as_str(), t.layer.index(s.n())?)));
                for (n, l) in tracks.chain(s.pours.iter().map(|p| (p.net.as_str(), p.layer))) {
                    on_nets.entry(n).or_default().insert(l);
                }
            }
            (of.iter())
                .filter_map(|i| {
                    let mine: Vec<usize> = match i.facts.net.filter(|_| kind == Kind::Net) {
                        Some(n) => on_nets.get(n)?.iter().copied().collect(),
                        None => i.layers.clone(),
                    };
                    let off: Vec<&str> = (mine.into_iter())
                        .filter(|l| !ok.get(*l).copied().unwrap_or(false))
                        .filter_map(|l| names.get(l).map(String::as_str))
                        .collect();
                    (!off.is_empty()).then(|| Hit {
                        said: format!("is on {}, not only {}", off.join(", "), allowed.join(", ")),
                        measured: off.len() as i64,
                        limit: 0,
                        unit: "count",
                        least: false,
                        ..on(i, json!({"layers": off, "allowed": allowed}))
                    })
                })
                .collect()
        }
        Require::Vias { max, per } => {
            let mut count: BTreeMap<&str, i64> = BTreeMap::new();
            for v in &items.b.shapes.vias {
                *count.entry(&v.net).or_default() += 1;
            }
            let joined = crate::board::lint::currents::connections(items.b.shapes);
            (of.iter())
                .filter_map(|i| {
                    let net = i.facts.net?;
                    let vias = *count.get(net)?;
                    let connections = match per {
                        super::require::Per::Net => 1,
                        super::require::Per::Connection => {
                            if crate::board::lint::currents::stitched(
                                items.b.shapes,
                                items.b.rules,
                                net,
                            ) {
                                return None;
                            }
                            joined.get(net).copied().unwrap_or(1)
                        }
                    };
                    let limit = i64::from(*max) * connections;
                    (vias > limit).then(|| Hit {
                        said: format!("has {vias} vias, past {limit}"),
                        measured: vias,
                        limit,
                        unit: "count",
                        least: false,
                        ..on(i, json!({"net": net}))
                    })
                })
                .collect()
        }
        Require::LengthRatio { max } => {
            let nets: BTreeSet<&str> = of.iter().filter_map(|i| i.facts.net).collect();
            let worst = routing::ratios(items.b.shapes, items.b.stackup, items.b.rules, &nets);
            (of.iter())
                .filter_map(|i| {
                    let net = i.facts.net?;
                    let w = worst.get(net)?;
                    let over =
                        i128::from(w.routed) * 1000 > i128::from(w.direct) * i128::from(*max);
                    over.then(|| Hit {
                        said: format!(
                            "runs {} from {} to {}, {} apart: past {:.2} times",
                            mm(w.routed),
                            short(&w.from),
                            short(&w.to),
                            mm(w.direct),
                            f64::from(*max) / 1e3
                        ),
                        measured: w.per_mille(),
                        limit: i64::from(*max),
                        unit: "per_mille",
                        least: false,
                        ..on(
                            i,
                            json!({"net": net, "from": w.from, "to": w.to,
                                       "routed_nm": w.routed, "direct_nm": w.direct}),
                        )
                    })
                })
                .collect()
        }
        Require::Corners { max } => {
            let nets: BTreeSet<&str> = of.iter().filter_map(|i| i.facts.net).collect();
            let worst = routing::most_bends(items.b.shapes, items.b.rules, &nets);
            (of.iter())
                .filter_map(|i| {
                    let net = i.facts.net?;
                    let (n, at) = *worst.get(net)?;
                    (n > i64::from(*max)).then(|| Hit {
                        said: format!("bends {n} times in a run, past {max}"),
                        measured: n,
                        limit: i64::from(*max),
                        unit: "count",
                        least: false,
                        ..on(i, json!({"net": net, "at": [at.x, at.y]}))
                    })
                })
                .collect()
        }
        Require::Reads(from) => (of.iter())
            .filter(|i| !reads(from, i.mdeg))
            .map(|i| Hit {
                said: format!("reads at {}", degrees(i.mdeg)),
                measured: i.mdeg,
                limit: 0,
                unit: "mdeg",
                least: false,
                ..on(i, json!({"reads": from}))
            })
            .collect(),
        Require::TextHeight { min, max } => {
            let [min, max] = [min, max].map(|t| t.as_deref().and_then(bound_nm));
            (of.iter())
                .filter_map(|i| {
                    let (limit, least) = match (min, max) {
                        (Some(m), _) if i.height < m => (m, true),
                        (_, Some(m)) if i.height > m => (m, false),
                        _ => return None,
                    };
                    let than = if least { "under" } else { "past" };
                    Some(Hit {
                        said: format!("is {} high, {than} {}", mm(i.height), mm(limit)),
                        measured: i.height,
                        limit,
                        unit: "nm",
                        least,
                        ..on(i, json!({}))
                    })
                })
                .collect()
        }
        // A schematic's, judged on its sheets.
        _ => Vec::new(),
    }
}

/// A finding on an item, the rest to fill in.
fn on(i: &Item, more: Value) -> Hit {
    Hit {
        on: Some(i.reference.clone()),
        said: String::new(),
        measured: 0,
        limit: 0,
        unit: "count",
        least: false,
        more,
    }
}

/// A reference without its board.
fn short(r: &str) -> &str {
    r.split_once(':').map_or(r, |x| x.1)
}

/// The allowed angle nearest to one, round the turn.
fn nearest_angle(all: &[i64], mdeg: i64) -> i64 {
    let off = |a: i64| {
        let d = (a - mdeg).rem_euclid(360_000);
        d.min(360_000 - d)
    };
    all.iter()
        .copied()
        .min_by_key(|a| (off(*a), *a))
        .unwrap_or(0)
}

/// Whether a text reading at `mdeg` (0° to 360°) reads from one of the
/// sides: `bottom` and `right` between them are DRC's `two`, `top` and
/// `left` the same turned half round.
fn reads(from: &ReadsFrom, mdeg: i64) -> bool {
    match from {
        ReadsFrom::Across(Reads::Across) => mdeg == 0,
        ReadsFrom::Sides(s) => {
            let side = if mdeg <= 45_000 || mdeg > 270_000 {
                Edge::Bottom
            } else if mdeg <= 90_000 {
                Edge::Right
            } else if mdeg <= 225_000 {
                Edge::Top
            } else {
                Edge::Left
            };
            s.contains(&side)
        }
    }
}

/// A `distance`'s findings on one item: the nearest too near, or too far.
fn distance<'a>(
    i: &'a Item<'a>,
    near: Option<Near<'a>>,
    min: Option<i64>,
    max: Option<i64>,
    others: &Others<'a>,
) -> Vec<Hit> {
    let Some(n) = near else {
        // Nothing but itself is no one to be far from; others on no layer
        // of its own are as far as can be.
        let alone = others.all.iter().all(|o| o.reference == i.reference);
        return match max {
            Some(limit) if !alone => vec![Hit {
                said: "shares no layer with any of them".into(),
                measured: i64::MAX,
                limit,
                unit: "nm",
                ..on(i, json!({"nearest": null}))
            }],
            _ => Vec::new(),
        };
    };
    let other = short(&n.item.reference);
    let mut out = Vec::new();
    let mut add = |limit: i64, least: bool, uncertain: bool| {
        let mut more = json!({"nearest": n.item.reference});
        if uncertain {
            more["uncertain"] = json!(true);
        }
        out.push(Hit {
            said: format!(
                "is {} from {other}, {} {}",
                mm(n.nm),
                if least { "under" } else { "past" },
                mm(limit)
            ),
            measured: n.nm,
            limit,
            unit: "nm",
            least,
            ..on(i, more)
        });
    };
    if let Some(m) = min {
        match n.under(m) {
            Verdict::No => {}
            v => add(m, true, v == Verdict::Uncertain),
        }
    }
    if let Some(m) = max {
        match n.within(m) {
            Verdict::Yes => {}
            v => add(m, false, v == Verdict::Uncertain),
        }
    }
    out
}

/// A `board_edge`'s finding on one item.
fn edge_of(
    items: &Items,
    i: &Item,
    min: Option<i64>,
    max: Option<i64>,
    edge: Option<Edge>,
    edges: &[(Option<usize>, Body)],
    outline: Option<Rect>,
) -> Option<Hit> {
    let name = match edge {
        Some(Edge::Left) => "left ",
        Some(Edge::Right) => "right ",
        Some(Edge::Top) => "top ",
        Some(Edge::Bottom) => "bottom ",
        None => "",
    };
    // The distance, and whether it is under the least or within the most.
    let (nm, under, within) = match edge {
        Some(e) => {
            let side = match e {
                Edge::Left => EdgeSide::Left,
                Edge::Right => EdgeSide::Right,
                Edge::Top => EdgeSide::Top,
                Edge::Bottom => EdgeSide::Bottom,
            };
            // One over the edge is at it.
            let d = crate::board::place::from_side(outline?, i.bounds, side).max(0);
            (d, min.map(|m| sure(d < m)), max.map(|m| sure(d <= m)))
        }
        None => {
            let (nm, v) = between(items.bodies(i), edges)?;
            (
                nm,
                min.map(|m| any(v.iter().map(|(a, b)| measure::closer(a, b, m)))),
                max.map(|m| any(v.iter().map(|(a, b)| measure::within(a, b, m)))),
            )
        }
    };
    let (limit, least, v) = match (under, within) {
        (Some(v), _) if v != Verdict::No => (min?, true, v),
        (_, Some(v)) if v != Verdict::Yes => (max?, false, v),
        _ => return None,
    };
    let mut more = json!({"edge": edge});
    if v == Verdict::Uncertain {
        more["uncertain"] = json!(true);
    }
    Some(Hit {
        said: format!(
            "is {} from the board's {name}edge, {} {}",
            mm(nm),
            if least { "under" } else { "past" },
            mm(limit)
        ),
        measured: nm,
        limit,
        unit: "nm",
        least,
        ..on(i, more)
    })
}
