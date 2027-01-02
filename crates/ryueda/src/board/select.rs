//! Which of a board's owners a query matches (ryueda 19.C, #1584): the
//! window's pickable owners (`board::scene::Owner`), each with the facts
//! its check knows (net, class, pair, kind, layers, side) and its part's
//! (designator, value, footprint, tags, parameters, category), and the
//! open findings that name it. `within` is resolved first, over the
//! copper index ([`super::near`]).

use super::connect::Connectivity;
use super::drc::BoardCheck;
use super::load::BoardFiles;
use super::rules::Rules;
use super::scene::Owner;
use super::shapes::BoardShapes;
use crate::error::Result;
use crate::project::Project;
use crate::query::{Kind, Query, Side, Subject};
use std::collections::{BTreeMap, BTreeSet};

/// A pad's copper sides, for its kind.
#[derive(Clone, Copy, Debug)]
pub struct PadKind {
    pub top: bool,
    pub bottom: bool,
    pub inner: bool,
}

/// An owner's kind in the query's words: a pad through or surface, a
/// track an arc when its path has one.
pub fn owner_kind(kind: &str, pad: Option<PadKind>, arc: bool) -> Kind {
    match kind {
        "pad" => match pad {
            Some(p) => super::shapes::pad_kind(p.top, p.bottom, p.inner),
            None => Kind::SmdPad,
        },
        "track" if arc => Kind::Arc,
        "track" => Kind::Track,
        "via" => Kind::Via,
        "hole" => Kind::Hole,
        "pour" => Kind::Pour,
        "drawing" => Kind::Drawing,
        "keepout" => Kind::Keepout,
        "outline" => Kind::Outline,
        _ => Kind::Part,
    }
}

/// Each reference an open finding names, with the codes: anything under
/// a part also under its part (`b:R1/1` names `b:R1`).
pub fn findings_by_ref<I>(found: I) -> BTreeMap<String, BTreeSet<String>>
where
    I: IntoIterator<Item = (String, Vec<String>)>,
{
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (code, refs) in found {
        for r in refs {
            if let Some((board, rest)) = r.split_once(':')
                && let Some((part, _)) = rest.split_once('/')
                && !matches!(
                    part,
                    "track" | "via" | "hole" | "pour" | "drawing" | "keepout" | "net"
                )
            {
                out.entry(format!("{board}:{part}"))
                    .or_default()
                    .insert(code.clone());
            }
            out.entry(r).or_default().insert(code.clone());
        }
    }
    out
}

/// What a part brings to its owners' subjects.
#[derive(Clone, Debug, Default)]
pub struct PartFacts {
    pub value: Option<String>,
    pub footprint: Option<String>,
    pub tags: BTreeSet<String>,
    pub params: BTreeMap<String, String>,
    pub category: Option<String>,
}

/// What matching a board needs beyond its owners.
pub struct Facts<'a> {
    pub shapes: &'a BoardShapes,
    pub conn: &'a Connectivity,
    pub rules: &'a Rules,
    /// By designator.
    pub parts: BTreeMap<String, PartFacts>,
    /// Tracks whose path has an arc, by reference.
    pub arcs: BTreeSet<String>,
    pub findings: BTreeMap<String, BTreeSet<String>>,
}

impl<'a> Facts<'a> {
    /// Shapes, copper and rules alone: no parts, arcs or findings.
    pub fn bare(shapes: &'a BoardShapes, conn: &'a Connectivity, rules: &'a Rules) -> Facts<'a> {
        Facts {
            shapes,
            conn,
            rules,
            parts: BTreeMap::new(),
            arcs: BTreeSet::new(),
            findings: BTreeMap::new(),
        }
    }
}

/// [`Facts`] of a checked board: its design's parts, its arc tracks and
/// its open, unwaived findings.
pub fn facts<'a>(p: &Project, b: &BoardFiles, c: &'a BoardCheck, q: &Query) -> Facts<'a> {
    let mut f = Facts::bare(&c.shapes, &c.conn, &c.rules);
    // Only what the query asks: a part's facts flatten the design, so
    // the scale board's `kind=via net=…` must not pay for them.
    let (mut parts, mut kinds, mut found) = (false, false, false);
    q.walk("", &mut |_, t| match t {
        Query::Footprint(_)
        | Query::Value(_)
        | Query::Tag(_)
        | Query::Param(_)
        | Query::Category(_) => parts = true,
        Query::Kind(_) => kinds = true,
        Query::Finding(_) => found = true,
        _ => {}
    });
    if parts {
        f.parts = parts_of(p, b);
    }
    if !found && !kinds {
        return f;
    }
    if !kinds {
        f.findings = open_findings(c);
        return f;
    }
    f.arcs = b
        .tracks
        .iter()
        .filter(|(_, t)| {
            t.item
                .as_ref()
                .ok()
                .and_then(|t| t.path.as_ref())
                .is_some_and(|path| {
                    path.edges
                        .iter()
                        .any(|e| matches!(e, super::file::Op::Arc { .. }))
                })
        })
        .map(|(id, _)| format!("{}:track/{id}", b.id))
        .collect();
    if found {
        f.findings = open_findings(c);
    }
    f
}

/// The check's open, unwaived findings by the references they name.
fn open_findings(c: &BoardCheck) -> BTreeMap<String, BTreeSet<String>> {
    findings_by_ref(c.findings.iter().filter(|x| x.waived.is_none()).map(|x| {
        let code = serde_json::to_value(x.code)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        (code, x.refs.clone())
    }))
}

/// Each placed part's facts by designator (the label its pads'
/// references start with).
fn parts_of(p: &Project, b: &BoardFiles) -> BTreeMap<String, PartFacts> {
    let mut out = BTreeMap::new();
    let Some(design) = b.board.item.as_ref().ok().map(|x| x.design.clone()) else {
        return out;
    };
    let Ok((netlist, occs)) = super::occ::occurrences(p, &design) else {
        return out;
    };
    let flat: BTreeMap<String, &crate::netlist::Occurrence> = netlist
        .occurrences
        .iter()
        .map(|n| (super::occ::local(&design, &n.reference), n))
        .collect();
    for o in &occs {
        let mut f = PartFacts {
            value: o.value.clone(),
            footprint: o.footprint_ref.clone(),
            ..PartFacts::default()
        };
        if let Some(n) = flat.get(&o.reference) {
            if let Some(lc) =
                crate::erc::placed_libcomp(p, &n.of).and_then(|l| l.item.as_ref().ok())
            {
                f.params.extend(lc.parameters.clone());
                f.category = Some(lc.category().0.as_str().to_owned());
                if f.value.is_none() && !lc.value.is_empty() {
                    f.value = Some(lc.value.clone());
                }
            }
            let comp = p
                .conn
                .blocks
                .get(&n.block)
                .and_then(|x| x.components.get(&n.component))
                .and_then(|x| x.item.as_ref().ok());
            if let Some(cmp) = comp {
                f.params.extend(cmp.parameters.clone());
                f.tags.extend(cmp.tags.iter().cloned());
            }
        }
        if o.dnp {
            f.tags.insert("dnp".into());
        }
        out.insert(o.label().to_owned(), f);
    }
    out
}

static EMPTY: BTreeSet<String> = BTreeSet::new();

/// The owners `q` matches, in the owners' order (by reference), each
/// with the kind it matched as; `within` resolved first.
pub fn select(f: &Facts, owners: &[Owner], q: &Query) -> Result<Vec<(String, Kind)>> {
    q.check()?;
    let mut q = q.clone();
    if q.has_within() {
        q.resolve_within(&mut |d, of| reach(f, owners, d, of))?;
    }
    let pads: BTreeMap<&str, PadKind> = f
        .shapes
        .pads
        .iter()
        .map(|x| {
            (
                x.reference.as_str(),
                PadKind {
                    top: x.top,
                    bottom: x.bottom,
                    inner: x.inner,
                },
            )
        })
        .collect();
    // Per-owner facts only a term asks for: the scale board has 59,661
    // owners, and a list of layers each is a bar's worth of allocation.
    let (mut layered, mut sided) = (false, false);
    q.walk("", &mut |_, t| match t {
        Query::Layer(_) => layered = true,
        Query::Side(_) => sided = true,
        _ => {}
    });
    let mut out = Vec::new();
    for o in owners {
        let kind = owner_kind(
            o.kind,
            pads.get(o.reference.as_str()).copied(),
            f.arcs.contains(&o.reference),
        );
        let layers: Vec<String> = if layered {
            o.layers
                .keys()
                .filter_map(|l| l.strip_prefix("copper.").map(str::to_owned))
                .collect()
        } else {
            Vec::new()
        };
        let side = if sided {
            let top = o.layers.keys().any(|l| l.ends_with(".top"));
            let bottom = o.layers.keys().any(|l| l.ends_with(".bottom"));
            match (top, bottom) {
                (true, false) => Some(Side::Top),
                (false, true) => Some(Side::Bottom),
                _ => None,
            }
        } else {
            None
        };
        let local = o.reference.split_once(':').map_or("", |(_, r)| r);
        let part = match kind {
            Kind::Part | Kind::SmdPad | Kind::ThPad => local.split('/').next(),
            _ => None,
        };
        let pf = part.and_then(|x| f.parts.get(x));
        let net = o.net.as_deref();
        let s = Subject {
            reference: Some(&o.reference),
            kind: Some(kind),
            net,
            class: net
                .and_then(|n| f.rules.class_of.get(n))
                .map(|x| x.as_str()),
            diff_pair: net
                .and_then(|n| f.rules.pair_of.get(n))
                .map(|(x, _)| x.as_str()),
            layers: Some(&layers),
            side,
            part,
            footprint: pf.and_then(|x| x.footprint.as_deref()),
            value: pf.and_then(|x| x.value.as_deref()),
            tags: pf.map(|x| &x.tags),
            params: pf.map(|x| &x.params),
            category: pf.and_then(|x| x.category.as_deref()),
            findings: Some(f.findings.get(&o.reference).unwrap_or(&EMPTY)),
            ..Subject::default()
        };
        if q.matches(&s) {
            out.push((o.reference.clone(), kind));
        }
    }
    Ok(out)
}

/// The owners within `d` of the copper of every owner `of` matches,
/// never those owners themselves: each matched owner's copper pieces
/// asked of the copper index (`near_body`: exact, an uncertain distance
/// counted as within). Owners with no copper (parts' courtyards, holes,
/// drawings off copper, keepouts) neither reach nor are reached.
fn reach(f: &Facts, owners: &[Owner], d: i64, of: &Query) -> Result<BTreeSet<String>> {
    let from: BTreeSet<String> = select(f, owners, of)?.into_iter().map(|(r, _)| r).collect();
    if from.is_empty() {
        return Ok(BTreeSet::new());
    }
    let built = &f.conn.built;
    let index = f.conn.copper.bodies();
    // `b:R1/1#hole` and a part's graphic (`b:R1#graphic/g`) are their
    // owner's.
    let owner_of = |k: &super::layout::Key| -> String {
        let r = built.reference(k);
        match r.split_once('#') {
            Some((a, _)) => a.to_owned(),
            None => r,
        }
    };
    let mut out = BTreeSet::new();
    for (k, item) in &built.layout.items {
        if !from.contains(&owner_of(k)) {
            continue;
        }
        for (_, b) in f.conn.copper.piece_bodies(k) {
            for hit in index.near_body(item.layer, &b, d) {
                let r = owner_of(&hit.key);
                if !from.contains(&r) {
                    out.insert(r);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    /// Two surface pads of R1 on net `a` 1 mm apart, a track `t1` of `a`
    /// between them, a track `t2` of `b` 0.3 mm off it, and a via of `b`.
    pub(crate) fn small() -> (BoardShapes, Connectivity, Rules) {
        let mut s = board(20 * MM, 10 * MM);
        s.id = "b".into();
        s.smd("R1", "1", (5 * MM, 5 * MM), (MM / 2, MM / 2), Some("a"))
            .smd("R1", "2", (6 * MM, 5 * MM), (MM / 2, MM / 2), Some("a"))
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                250 * UM,
                &[(5 * MM, 5 * MM), (6 * MM, 5 * MM)],
            )
            .track(
                "t2",
                "b",
                CopperLayer::Top,
                250 * UM,
                &[(4 * MM, 5_550 * UM), (7 * MM, 5_550 * UM)],
            )
            .via("v1", "b", (8 * MM, 5_550 * UM), 300 * UM, 600 * UM);
        drawn(&mut s);
        let c = crate::board::connect::connect("b", &s);
        let rules = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            None,
            Default::default(),
        );
        (s, c, rules)
    }

    /// The test board's tracks and vias drawn on their layers, as
    /// `shapes::build` draws a board's, so the scene has owners for them.
    fn drawn(s: &mut BoardShapes) {
        let names = crate::board::stackup::names(s.n());
        let n = s.n();
        for t in s.tracks.clone() {
            let l = t.layer.index(n).expect("a test layer");
            s.layers
                .entry(names[l].clone())
                .or_default()
                .push((format!("b:track/{}", t.id), t.shape.clone()));
        }
        for v in s.vias.clone() {
            for name in &names[v.from..=v.to] {
                s.layers
                    .entry(name.clone())
                    .or_default()
                    .push((format!("b:via/{}", v.id), v.shape.clone()));
            }
        }
    }

    fn by(text: &str) -> Vec<String> {
        let (s, c, rules) = small();
        let owners = crate::board::scene::owners(&s, &mut Default::default());
        let f = Facts::bare(&s, &c, &rules);
        select(&f, &owners, &crate::querytext::parse(text).unwrap())
            .unwrap()
            .into_iter()
            .map(|(r, _)| r)
            .collect()
    }

    #[test]
    fn an_owner_s_kind_reads_as_the_query_s() {
        let pad = |top, bottom, inner| PadKind { top, bottom, inner };
        assert_eq!(
            owner_kind("pad", Some(pad(true, false, false)), false),
            Kind::SmdPad
        );
        assert_eq!(
            owner_kind("pad", Some(pad(true, true, true)), false),
            Kind::ThPad
        );
        assert_eq!(
            owner_kind("pad", Some(pad(true, true, false)), false),
            Kind::ThPad
        );
        assert_eq!(owner_kind("track", None, true), Kind::Arc);
        assert_eq!(owner_kind("track", None, false), Kind::Track);
        for (k, want) in [
            ("via", Kind::Via),
            ("hole", Kind::Hole),
            ("pour", Kind::Pour),
            ("part", Kind::Part),
            ("drawing", Kind::Drawing),
            ("keepout", Kind::Keepout),
            ("outline", Kind::Outline),
        ] {
            assert_eq!(owner_kind(k, None, false), want, "{k}");
        }
    }

    #[test]
    fn a_finding_on_a_pad_names_its_part_too() {
        let f = findings_by_ref([(
            "drc_clearance".to_owned(),
            vec!["b:R1/1".to_owned(), "b:track/t1".to_owned()],
        )]);
        assert!(f["b:R1/1"].contains("drc_clearance"));
        assert!(f["b:R1"].contains("drc_clearance"));
        assert!(f["b:track/t1"].contains("drc_clearance"));
        assert!(!f.contains_key("b:track"));
    }

    #[test]
    fn a_board_s_owners_match_by_kind_net_layer_and_part() {
        assert_eq!(by("kind=track"), ["b:track/t1", "b:track/t2"]);
        assert_eq!(by("kind=track net=a"), ["b:track/t1"]);
        assert_eq!(by("kind=smd_pad"), ["b:R1/1", "b:R1/2"]);
        assert_eq!(by("kind=pad part=R1"), ["b:R1/1", "b:R1/2"]);
        assert_eq!(
            by("kind=via layer=bottom"),
            ["b:via/v1"],
            "a via is on every layer it spans"
        );
        assert!(by("kind=th_pad").is_empty());
        assert_eq!(by("kind=outline"), ["b:outline"]);
        // A part fact unknown on a track: never a match, even negated.
        assert!(by("kind=track !tag=dnp").is_empty());
    }

    #[test]
    fn within_is_what_lies_within_reach_of_what_of_matches() {
        // t2 is 0.3 mm from t1's edge less half widths: 0.55 - 0.125 - 0.125.
        assert_eq!(
            by("within=0.35mm:(kind=track net=a) kind=track"),
            ["b:track/t2"]
        );
        assert!(by("within=0.2mm:(kind=track net=a) kind=track").is_empty());
        // Never the matched owners themselves.
        assert!(
            !by("within=1mm:(part=R1)")
                .iter()
                .any(|r| r.starts_with("b:R1/"))
        );
        // Nested: within of a within.
        assert_eq!(
            by("within=3mm:(within=0.35mm:(net=a) kind=track) kind=via"),
            ["b:via/v1"]
        );
    }
}
