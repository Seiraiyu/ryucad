//! What 16.F's query terms ask of an item (ryueda 16.F): whether its
//! copper lies wholly inside a pour of its own net (`in_pour`), and which
//! via styles a via is (`via_style`). Built by each check from its shapes,
//! and only for the terms some scope asks.

use super::drc::Dirty;
use super::pour::PourInfo;
use super::rules::{ItemFacts, Rules, RulesFile, ViaStyle};
use super::shapes::{BoardShapes, Obj};
use crate::query::Query;
use ryu_board::geom::{Edge, Pen, Point, Rect, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Whether some scope of the file asks `in_pour`, and `via_style`.
pub fn asks(r: &RulesFile) -> (bool, bool) {
    let (mut pour, mut style) = (false, false);
    for s in r.scoped.values() {
        for q in std::iter::once(&s.scope).chain(s.scope2.as_ref()) {
            q.walk("", &mut |_, t| match t {
                Query::InPour(_) => pour = true,
                Query::ViaStyle(_) => style = true,
                _ => {}
            });
        }
    }
    (pour, style)
}

/// Every via style the file defines, by ID: the defaults', each class's
/// and each scoped rule's (an ID names one style wherever it is written:
/// the file's faults say so).
pub fn styles(r: &RulesFile) -> BTreeMap<&str, &ViaStyle> {
    let mut out = BTreeMap::new();
    let sets = std::iter::once(&r.defaults)
        .chain(r.classes.values())
        .chain(r.scoped.values().map(|s| &s.set));
    for set in sets {
        for v in set.via_styles.iter().flatten() {
            out.entry(v.id.as_str()).or_insert(v);
        }
    }
    out
}

/// A pour's fill as `in_pour` asks it: its regions, one or more to each
/// tile it was filled in, with their boxes; each region's copper and what
/// of its outline is the pour's own edge, worked out once asked.
struct FillOf<'a> {
    regions: &'a [Arc<Shape>],
    bounds: Vec<Option<Rect>>,
    parts: Vec<OnceCell<(Body, Body)>>,
}

impl<'a> FillOf<'a> {
    fn of(p: &'a PourInfo) -> FillOf<'a> {
        FillOf {
            regions: &p.regions,
            bounds: p.regions.iter().map(|r| r.bounds()).collect(),
            parts: p.regions.iter().map(|_| OnceCell::new()).collect(),
        }
    }

    /// The regions whose boxes meet `b`.
    fn near(&self, b: &Rect) -> Vec<usize> {
        (0..self.bounds.len())
            .filter(|&i| self.bounds[i].is_some_and(|r| meet(&r, b)))
            .collect()
    }

    /// Region `i`'s copper, and its outline less its seams: an edge along
    /// a side of its box is a tile's side where another region's outline
    /// runs along it too, and only the rest of it is the pour's edge.
    fn part(&self, i: usize, opts: &BodyOptions) -> &(Body, Body) {
        self.parts[i].get_or_init(|| {
            let mut edge = Shape::default();
            if let Some(b) = self.bounds[i] {
                let others: Vec<Edge> = self
                    .near(&b)
                    .into_iter()
                    .filter(|&j| j != i)
                    .flat_map(|j| edges(&self.regions[j]))
                    .filter(|e| on_side(e, &b))
                    .collect();
                for e in edges(&self.regions[i]) {
                    let own = if on_side(&e, &b) {
                        uncovered(&e, &others)
                    } else {
                        vec![e]
                    };
                    edge.parts.extend(own.into_iter().map(|e| Part {
                        polarity: Polarity::Positive,
                        piece: Piece::Stroke(Stroke {
                            path: vec![e],
                            pen: Pen::Round(0),
                        }),
                    }));
                }
            }
            (
                Body::of_shape(&self.regions[i], opts),
                Body::of_shape(&edge, opts),
            )
        })
    }

    /// Whether a shape lies wholly inside the pour, clear of its edge:
    /// each of its solids starts on the pour's copper, and none meets the
    /// pour's edge, so none leaves it. An uncertain verdict is not inside.
    fn holds(&self, b: &Rect, body: &Body, opts: &BodyOptions) -> bool {
        let near = self.near(b);
        !body.solids.is_empty()
            && body.solids.iter().all(|x| {
                near.iter()
                    .any(|&i| measure::contains(&self.part(i, opts).0, x.probe()).is_yes())
            })
            && near
                .iter()
                .all(|&i| measure::touches(body, &self.part(i, opts).1) == Verdict::No)
    }
}

/// Every edge of a shape's regions, outlines and holes.
fn edges(s: &Shape) -> Vec<Edge> {
    s.parts
        .iter()
        .filter_map(|p| match &p.piece {
            Piece::Region(r) => Some(r),
            _ => None,
        })
        .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
        .flat_map(|c| c.edges().iter().copied())
        .collect()
}

/// A straight edge along x or y: whether it is upright, where it stands
/// and what it spans.
fn along(e: &Edge) -> Option<(bool, i64, i64, i64)> {
    let Edge::Segment(s) = e else {
        return None;
    };
    if s.a.x == s.b.x {
        Some((true, s.a.x, s.a.y.min(s.b.y), s.a.y.max(s.b.y)))
    } else if s.a.y == s.b.y {
        Some((false, s.a.y, s.a.x.min(s.b.x), s.a.x.max(s.b.x)))
    } else {
        None
    }
}

/// Whether an edge runs along a side of a box.
fn on_side(e: &Edge, b: &Rect) -> bool {
    along(e).is_some_and(|(up, at, ..)| {
        if up {
            at == b.min.x || at == b.max.x
        } else {
            at == b.min.y || at == b.max.y
        }
    })
}

/// What of an edge along x or y no edge of `others` runs along: exact, in
/// whole nanometres.
fn uncovered(e: &Edge, others: &[Edge]) -> Vec<Edge> {
    let Some((up, at, lo, hi)) = along(e) else {
        return vec![*e];
    };
    let mut over: Vec<(i64, i64)> = others
        .iter()
        .filter_map(along)
        .filter(|&(u, a, l, h)| u == up && a == at && l < hi && h > lo)
        .map(|(_, _, l, h)| (l, h))
        .collect();
    over.sort_unstable();
    let point = |v: i64| {
        if up {
            Point::new(at, v)
        } else {
            Point::new(v, at)
        }
    };
    let (mut out, mut from) = (Vec::new(), lo);
    for (l, h) in over {
        if l > from {
            out.push(Edge::line(point(from), point(l)));
        }
        from = from.max(h);
    }
    if from < hi {
        out.push(Edge::line(point(from), point(hi)));
    }
    out
}

/// The board's fills, by layer and net.
struct Fills<'a> {
    by: BTreeMap<(usize, &'a str), Vec<FillOf<'a>>>,
    opts: BodyOptions,
}

impl<'a> Fills<'a> {
    fn of(s: &'a BoardShapes) -> Fills<'a> {
        let mut by: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for p in &s.pours {
            by.entry((p.layer, p.net.as_str()))
                .or_default()
                .push(FillOf::of(p));
        }
        Fills {
            by,
            opts: BodyOptions::default(),
        }
    }

    /// Whether `shape` lies wholly inside a pour of `net` on layer `l`,
    /// clear of its edge. The seams between a fill's tiles are no edge of
    /// the pour (#2209).
    fn hold(&self, l: usize, net: &str, shape: &Shape) -> bool {
        let (Some(fills), Some(b)) = (self.by.get(&(l, net)), shape.bounds()) else {
            return false;
        };
        let body = Body::of_shape(shape, &self.opts);
        fills.iter().any(|f| f.holds(&b, &body, &self.opts))
    }
}

/// Whether two boxes meet.
fn meet(a: &Rect, b: &Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// The IDs of the styles a via of this drill and diameter is of.
fn held(
    styles: &BTreeMap<&str, &ViaStyle>,
    (drill, diameter): (i64, i64),
    (from, to): (usize, usize),
    n: usize,
) -> Vec<String> {
    (styles.values())
        .filter(|st| st.holds(drill, diameter, from, to, n))
        .map(|st| st.id.clone())
        .collect()
}

/// [`held`], of one via by its size and its span.
pub(crate) fn via_styles(
    f: &super::rules::RulesFile,
    size: (i64, i64),
    span: (usize, usize),
    n: usize,
) -> Vec<String> {
    held(&styles(f), size, span, n)
}

/// The facts the rules' scopes ask of the board's items.
pub fn of(rules: &Rules, s: &BoardShapes, board: &str) -> ItemFacts {
    after(rules, s, board, None).0
}

/// [`of`], given the last check's facts and what the edit since changed:
/// `in_pour` is asked again only of what changed and of what lies near
/// copper that did, a pour's regions among it. With them, every reference
/// whose `in_pour` answer isn't the last one's (ryueda 27.A).
pub(crate) fn after(
    rules: &Rules,
    s: &BoardShapes,
    board: &str,
    last: Option<(Arc<ItemFacts>, &Dirty)>,
) -> (ItemFacts, BTreeSet<String>) {
    let mut changed = BTreeSet::new();
    let (asks_in_pour, asks_via_style) = asks(&rules.file);
    let (asks_in_pour, asks_via_style) = (
        asks_in_pour || rules.lint_asks.0,
        asks_via_style || rules.lint_asks.1,
    );
    let mut out = ItemFacts {
        asks_in_pour,
        asks_via_style,
        ..ItemFacts::default()
    };
    let n = s.n();
    if asks_via_style {
        let styles = styles(&rules.file);
        for v in &s.vias {
            let ids = held(&styles, (v.drill_nm, v.diameter_nm), (v.from, v.to), n);
            if !ids.is_empty() {
                out.via_styles.insert(format!("{board}:via/{}", v.id), ids);
            }
        }
    }
    if !asks_in_pour {
        return (out, changed);
    }
    // Facts nobody asked before say nothing of who is in a pour.
    let edit = match last {
        Some((l, d)) if l.asks_in_pour => {
            out.in_pour = Arc::unwrap_or_clone(l).in_pour;
            Some(d)
        }
        _ => None,
    };
    let n = s.n();
    let fills = Fills::of(s);
    let near = |x: Option<&Shape>| {
        let d = edit.expect("asked of an edit only");
        x.and_then(Shape::bounds)
            .is_some_and(|b| d.marks.iter().any(|m| meet(m, &b)))
    };
    let mut say = |reference: String, inside: bool| {
        let was = if inside {
            !out.in_pour.insert(reference.clone())
        } else {
            out.in_pour.remove(&reference)
        };
        // Said twice, an answer may come back to what it was.
        if was != inside && edit.is_some() && !changed.remove(&reference) {
            changed.insert(reference);
        }
    };
    // What the edit took away, and what it changed, asked again below.
    let (track, via) = (format!("{board}:track/"), format!("{board}:via/"));
    if let Some(d) = edit {
        for o in &d.objs {
            match o {
                Obj::Track(id) => say(format!("{track}{id}"), false),
                Obj::Via(id) => say(format!("{via}{id}"), false),
                _ => {}
            }
        }
        for r in &d.refs {
            if !r.starts_with(&track) && !r.starts_with(&via) {
                say(r.clone(), false);
            }
        }
    }
    for t in &s.tracks {
        if edit.is_some_and(|d| !d.objs.contains(&Obj::Track(t.id.clone())))
            && !near(Some(&t.shape))
        {
            continue;
        }
        let inside = t
            .layer
            .index(n)
            .is_some_and(|l| fills.hold(l, &t.net, &t.shape));
        say(format!("{track}{}", t.id), inside);
    }
    for v in &s.vias {
        if edit.is_some_and(|d| !d.objs.contains(&Obj::Via(v.id.clone())))
            && !(v.from..=v.to).any(|l| near(v.copper_on(l, n)))
        {
            continue;
        }
        let inside =
            (v.from..=v.to).any(|l| v.copper_on(l, n).is_some_and(|c| fills.hold(l, &v.net, c)));
        say(format!("{via}{}", v.id), inside);
    }
    for p in &s.pads {
        if edit.is_some_and(|d| !d.refs.contains(&p.reference))
            && !(0..n).any(|l| near(p.copper_on(l, n)))
        {
            continue;
        }
        let inside = p.net.as_deref().is_some_and(|net| {
            (0..n).any(|l| p.copper_on(l, n).is_some_and(|c| fills.hold(l, net, c)))
        });
        say(p.reference.clone(), inside);
    }
    (out, changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{Kind, Subject};
    use serde_json::json;

    fn style(id: &str, drill: i64, dia: i64) -> ViaStyle {
        serde_json::from_value(json!({"id": id, "drill_nm": drill, "diameter_nm": dia})).unwrap()
    }

    #[test]
    fn via_style_matches_by_drill_diameter_and_span() {
        let st = style("std", 300_000, 600_000);
        assert!(st.holds(300_000, 600_000, 0, 3, 4));
        assert!(!st.holds(300_001, 600_000, 0, 3, 4));
        assert!(!st.holds(300_000, 599_999, 0, 3, 4));
        // A through style isn't a blind via.
        assert!(!st.holds(300_000, 600_000, 0, 1, 4));
        let blind: ViaStyle = serde_json::from_value(
            json!({"id": "b", "drill_nm": 100_000, "diameter_nm": 250_000, "from": "top", "to": "in1"}),
        )
        .unwrap();
        assert!(blind.holds(100_000, 250_000, 0, 1, 4));
        assert!(!blind.holds(100_000, 250_000, 0, 3, 4));
        // The query: a via of a style, a via of none, and a track.
        let q: Query = serde_json::from_value(json!({"via_style": "std"})).unwrap();
        let ids = vec!["std".to_owned()];
        let via = |v: &'static [String]| Subject {
            kind: Some(Kind::Via),
            via_styles: Some(v),
            ..Subject::default()
        };
        let ids: &'static [String] = Box::leak(ids.into_boxed_slice());
        assert!(q.matches(&via(ids)));
        assert!(!q.matches(&via(&[])));
        let track = Subject {
            kind: Some(Kind::Track),
            ..Subject::default()
        };
        assert_eq!(q.eval(&track), Some(false));
    }

    #[test]
    fn styles_are_gathered_from_every_set() {
        let r: RulesFile = serde_json::from_value(json!({
            "defaults": {"via_styles": [{"id": "std", "drill_nm": 300000, "diameter_nm": 600000}]},
            "scoped": {"hv": {"priority": 1, "scope": {"net": "HV*"},
                "set": {"via_styles": [{"id": "big", "drill_nm": 400000, "diameter_nm": 800000}]}}},
        }))
        .unwrap();
        let s = styles(&r);
        assert_eq!(s.keys().copied().collect::<Vec<_>>(), ["big", "std"]);
        assert_eq!(asks(&r), (false, false));
    }

    /// ryueda 16.F: `in_pour` holds copper wholly inside a pour of its own
    /// net on its layer; not copper at the pour's edge, nor inside
    /// another net's pour.
    #[test]
    fn in_pour_matches_copper_wholly_inside_its_own_pour() {
        use crate::board::file::CopperLayer;
        use crate::board::pour::{Pour, PourInfo};
        use crate::board::testing::{MM, UM, board};
        let mut s = board(30 * MM, 20 * MM);
        s.track(
            "in",
            "gnd",
            CopperLayer::Top,
            200 * UM,
            &[(4 * MM, 4 * MM), (8 * MM, 4 * MM)],
        )
        .track(
            "edge",
            "gnd",
            CopperLayer::Top,
            200 * UM,
            &[(10 * MM, 8 * MM), (20 * MM, 8 * MM)],
        )
        .track(
            "other",
            "sig",
            CopperLayer::Top,
            200 * UM,
            &[(4 * MM, 10 * MM), (8 * MM, 10 * MM)],
        );
        s.pours.push(PourInfo {
            source: [0; 32],
            area: None,
            after: Vec::new(),
            drawn: Default::default(),
            id: crate::id::Id::parse("p1", "pour").unwrap(),
            net: "gnd".into(),
            whole: false,
            layer: 0,
            rules: Rules::plain(&crate::board::preset::JLC_2L)
                .pour(&Pour::whole("gnd", CopperLayer::Top)),
            polygons: Default::default(),
            regions: vec![std::sync::Arc::new(crate::board::testing::rect(
                ryu_board::geom::Point::new(8 * MM, 8 * MM),
                14 * MM,
                14 * MM,
            ))],
            places: vec![(0, 0, 0)],
            islands_removed: 0,
            uncertain: vec![],
            thermals: vec![],
            tiled: Default::default(),
            grown: Default::default(),
            summed: Default::default(),
        });
        let file: RulesFile = serde_json::from_value(json!({
            "scoped": {"p": {"priority": 1, "scope": {"in_pour": true}, "set": {"clearance_nm": 100000}}},
        }))
        .unwrap();
        let rules = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L.clone()),
            Some(file),
            BTreeMap::new(),
        );
        let f = of(&rules, &s, "b");
        assert!(f.asks_in_pour && !f.asks_via_style);
        assert_eq!(
            f.in_pour.iter().map(String::as_str).collect::<Vec<_>>(),
            ["b:track/in"],
            "{f:#?}"
        );
    }

    /// #2209: a pour is filled in tiles, and copper over their seams, or
    /// over the corner four of them share, is as much inside it as copper
    /// in one tile. Copper past the pour's edge, or over a cutout, isn't,
    /// wherever the seams lie.
    #[test]
    fn in_pour_holds_copper_over_the_fills_tile_seams() {
        use crate::board::file::{Contour, CopperLayer, Op};
        use crate::board::pour::{Pour, fill_all};
        use crate::board::testing::{MM, UM, board};
        let mut s = board(40 * MM, 40 * MM);
        let rect = |x0: i64, y0: i64, x1: i64, y1: i64| Contour {
            start: [x0, y0],
            edges: [[x1, y0], [x1, y1], [x0, y1], [x0, y0]]
                .map(|to| Op::Line { to })
                .to_vec(),
        };
        let top = CopperLayer::Top;
        let w = 200 * UM;
        s.track(
            "seam",
            "gnd",
            top,
            w,
            &[(6 * MM, 4 * MM), (10 * MM, 4 * MM)],
        )
        .track(
            "long",
            "gnd",
            top,
            w,
            &[(4 * MM, 6 * MM), (30 * MM, 6 * MM)],
        )
        .track(
            "corner",
            "gnd",
            top,
            w,
            &[(7 * MM, 7 * MM), (9 * MM, 9 * MM)],
        )
        .track(
            "edge",
            "gnd",
            top,
            w,
            &[(30 * MM, 12 * MM), (34 * MM, 12 * MM)],
        )
        .track(
            "hole",
            "gnd",
            top,
            w,
            &[(14 * MM, 20 * MM), (22 * MM, 20 * MM)],
        )
        .track(
            "round",
            "gnd",
            top,
            w,
            &[(14 * MM, 25 * MM), (22 * MM, 25 * MM)],
        )
        .track(
            "other",
            "sig",
            CopperLayer::Bottom,
            w,
            &[(6 * MM, 4 * MM), (10 * MM, 4 * MM)],
        )
        .via("v", "gnd", (8 * MM, 12 * MM), 300 * UM, 600 * UM)
        .round("u1", "1", (16 * MM, 12 * MM), 600 * UM, Some("gnd"));
        // Connected solid: a thermal pad stands in its own gap.
        let pour = Pour {
            whole: false,
            contour: Some(rect(2 * MM, 2 * MM, 32 * MM, 30 * MM)),
            cutouts: vec![rect(17 * MM, 18 * MM, 19 * MM, 22 * MM)],
            connect: crate::board::pour::Connect::Solid,
            ..Pour::whole("gnd", top)
        };
        let file: RulesFile = serde_json::from_value(json!({
            "scoped": {"p": {"priority": 1, "scope": {"in_pour": true}, "set": {"clearance_nm": 100000}}},
        }))
        .unwrap();
        let rules = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L.clone()),
            Some(file),
            BTreeMap::new(),
        );
        s.pours = fill_all(
            &[(crate::id::Id::parse("p1", "pour").unwrap(), pour)],
            &s,
            &rules,
            &crate::board::preset::JLC_2L,
            &[],
        );
        assert!(s.pours[0].regions.len() > 9, "filled in tiles");
        assert_eq!(
            of(&rules, &s, "b").in_pour.into_iter().collect::<Vec<_>>(),
            [
                "b:track/corner",
                "b:track/long",
                "b:track/round",
                "b:track/seam",
                "b:u1/1",
                "b:via/v"
            ],
        );
    }

    /// #2209: the answer is what the fill joined over its seams gives, for
    /// tracks thrown anywhere over a plane with holes round other nets'
    /// vias, some on the seams.
    #[test]
    fn in_pour_is_what_the_joined_fill_says() {
        use crate::board::file::CopperLayer;
        use crate::board::pour::{Pour, fill_all};
        use crate::board::room::Area;
        use crate::board::testing::{MM, UM, board};
        let rules = Rules::plain(&crate::board::preset::JLC_2L);
        let (mut inside, mut across) = (0, 0);
        for seed in 1..=4u64 {
            let mut r = seed;
            let mut upto = |n: i64| {
                r = r
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((r >> 33) as i64) % n
            };
            let mut s = board(32 * MM, 32 * MM);
            for k in 0..30 {
                // Every third on a seam.
                let x = if k % 3 == 0 {
                    8 * MM * (1 + upto(3))
                } else {
                    MM + upto(30 * MM)
                };
                let at = (x, MM + upto(30 * MM));
                s.via(&format!("v{k}"), "sig", at, 300 * UM, 600 * UM);
            }
            s.pours = fill_all(
                &[(
                    crate::id::Id::parse("p1", "pour").unwrap(),
                    Pour {
                        islands: crate::board::pour::Islands::Keep,
                        ..Pour::whole("gnd", CopperLayer::Top)
                    },
                )],
                &s,
                &rules,
                &crate::board::preset::JLC_2L,
                &[],
            );
            for k in 0..200 {
                let a = (MM + upto(30 * MM), MM + upto(30 * MM));
                let b = (
                    (a.0 + upto(8 * MM) - 4 * MM).clamp(MM, 31 * MM),
                    (a.1 + upto(8 * MM) - 4 * MM).clamp(MM, 31 * MM),
                );
                s.track(&format!("t{k}"), "gnd", CopperLayer::Top, 200 * UM, &[a, b]);
            }
            let opts = BodyOptions::default();
            let whole: Vec<Area> =
                ryu_copper::fill::union_all(std::slice::from_ref(&s.pours[0].polygons))
                    .polygons
                    .iter()
                    .filter_map(crate::board::pour::region)
                    .map(|x| Area::of(&x, &opts))
                    .collect();
            let fills = Fills::of(&s);
            for t in &s.tracks {
                let body = Body::of_shape(&t.shape, &opts);
                let want = whole.iter().any(|a| a.holds(&body));
                assert_eq!(
                    fills.hold(0, "gnd", &t.shape),
                    want,
                    "seed {seed}, {}",
                    t.id
                );
                let one = s.pours[0]
                    .regions
                    .iter()
                    .any(|x| Area::of(x, &opts).holds(&body));
                inside += usize::from(want);
                across += usize::from(want && !one);
            }
        }
        assert!(
            inside > 100 && across > 50,
            "{inside} inside, {across} over a seam"
        );
    }
}
