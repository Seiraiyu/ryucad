//! Copper an update adds beside the project's own edits (ryueda 27.C,
//! #2118, #2175): copper drawings the source draws and no earlier import
//! wrote, because its reader left them out. The user may have rerouted
//! since, so each comes in only where the copper it belongs to still is.

use crate::board::connect::{Connectivity, connect};
use crate::board::drc::IslandNets;
use crate::board::file as bf;
use crate::board::layout::Key;
use crate::board::load::BoardFiles;
use crate::board::pour::Pour;
use crate::board::shapes::{self, BoardShapes};
use crate::error::{Code, Result};
use crate::id::Id;
use crate::import::model::Note;
use crate::import::record::TextFate;
use crate::import::write::Planned;
use crate::library::Loaded;
use crate::project::Project;
use crate::session::Session;
use rayon::prelude::*;
use ryu_copper::connect::Node;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use std::collections::{BTreeMap, BTreeSet};

/// A planned copper drawing in the outline of a pour of its own net.
#[derive(Clone, Debug)]
pub(crate) struct InPour {
    pub board: Id,
    /// The source file it is from.
    pub source: String,
    pub drawing: Id,
    pub net: String,
}

impl InPour {
    fn path(&self) -> String {
        bf::route_path(&self.board, bf::DRAWINGS, &self.drawing)
    }
}

/// A planned copper text whose outline here isn't the source's: its font is
/// one the source only names, or its characters are a value we don't hold.
#[derive(Clone, Debug)]
pub(crate) struct Text {
    pub board: Id,
    pub source: String,
    pub drawing: Id,
    pub layer: String,
    pub text: String,
    /// `truetype`, `barcode` or `special_string`.
    pub why: &'static str,
    pub fate: TextFate,
}

impl Text {
    fn path(&self) -> String {
        bf::route_path(&self.board, bf::DRAWINGS, &self.drawing)
    }
}

/// The pours of a planned board as last filled, for its next build to
/// start from (#2348). Nothing is taken on trust: each tile of a fill is
/// kept only where all it is made from is the same, so the shapes are
/// `shapes::build`'s. The objects are made anew, as what they were built
/// from can't be told here: `shapes::pieces` reads what moved from the
/// board's files, and a drawing is taken out of the board alone.
#[derive(Clone, Debug)]
pub struct Filled(Vec<crate::board::pour::PourInfo>);

impl Filled {
    /// `shapes::build(view, b)`, its pours filled from `was`.
    pub fn build(view: &Project, b: &BoardFiles, was: Option<&Filled>) -> Result<BoardShapes> {
        #[cfg(test)]
        BUILDS.with(|c| c.borrow_mut().push(was.is_some()));
        let pours = was.map_or(&[][..], |w| &w.0);
        shapes::assemble(view, b, &shapes::pieces(view, b, None)?, pours)
    }

    /// The fills of shapes done with.
    pub fn of(mut s: BoardShapes) -> Filled {
        Filled(std::mem::take(&mut s.pours))
    }
}

#[cfg(test)]
thread_local! {
    /// This thread's builds by [`Filled::build`]: whether each started
    /// from an earlier one.
    static BUILDS: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What became of each text, for the import's record.
pub(crate) fn fates(texts: &[Text]) -> BTreeMap<String, TextFate> {
    texts.iter().map(|t| (t.path(), t.fate)).collect()
}

/// The reason a text is left out for ([`clear_texts`]).
const APPROXIMATE: &str = "approximate_text";

/// Leaves out of the plan each copper text whose outline here isn't the
/// source's wherever that would show as an error of the board's: where it
/// touches copper, breaks a clearance, the edge's or a mask opening's, or
/// where the clearance a pour keeps from it cuts a net apart. The rest
/// come in, in ryueda's font. Judged on the source's board alone, so an
/// update finds what the import did.
pub(crate) fn clear_texts(session: &Session, out: &mut Planned) -> Result<()> {
    if out.texts.is_empty() {
        return Ok(());
    }
    let _s = crate::profile::stage("import.plan.texts");
    let view = super::carried::source_view(session, &out.writes, &out.blobs)?;
    out.texts
        .sort_by(|a, b| (&a.board, &a.drawing).cmp(&(&b.board, &b.drawing)));
    for of in out.texts.chunk_by_mut(|a, b| a.board == b.board) {
        if let Some(b) = view.boards.get(&of[0].board) {
            let mut filled = None;
            clear(&view, b, of, &mut filled)?;
            out.filled.extend(filled.map(|f| (b.id.clone(), f)));
        }
    }
    let gone: BTreeSet<String> = out
        .texts
        .iter()
        .filter(|t| t.fate == TextFate::LeftOut)
        .map(Text::path)
        .collect();
    out.writes
        .0
        .retain(|(p, t)| t.is_none() || !gone.contains(p));
    Ok(())
}

/// Settles one board's texts, leaving its last build in `filled`.
fn clear(
    view: &Project,
    b: &BoardFiles,
    of: &mut [Text],
    filled: &mut Option<Filled>,
) -> Result<()> {
    let built = |of: &[Text], none: bool, filled: &Option<Filled>| {
        let mut b = b.clone();
        for t in of {
            if none || t.fate == TextFate::LeftOut {
                b.drawings.remove(&t.drawing);
            }
        }
        Filled::build(view, &b, filled.as_ref()).map(|s| {
            let c = connect(b.id.as_str(), &s);
            (s, c)
        })
    };
    // A board that can't be built is judged by the writes' check.
    let Ok((s, conn)) = built(of, false, filled) else {
        return Ok(());
    };
    let ids: BTreeSet<&Id> = of.iter().map(|t| &t.drawing).collect();
    let crowds = crate::board::drc::crowding(view, b, &s, &conn, &ids)?;
    *filled = Some(Filled::of(s));
    for t in of.iter_mut() {
        if crowds.contains(&t.drawing) {
            t.fate = TextFate::LeftOut;
        }
    }
    if of.iter().all(|t| t.fate == TextFate::LeftOut) {
        return Ok(());
    }
    let Ok((s, first)) = built(of, true, filled) else {
        return Ok(());
    };
    *filled = Some(Filled::of(s));
    while of.iter().any(|t| t.fate == TextFate::Kept) {
        let Ok((s, now)) = built(of, false, filled) else {
            return Ok(());
        };
        *filled = Some(Filled::of(s));
        let split = cut_off(&first, &now);
        if split.is_empty() {
            break;
        }
        let near: BTreeSet<usize> = split
            .iter()
            .filter_map(|piece| {
                of.iter()
                    .enumerate()
                    .filter(|(_, t)| t.fate == TextFate::Kept)
                    .filter_map(|(i, t)| {
                        let g = b.drawings.get(&t.drawing)?.item.as_ref().ok()?;
                        Some((away(g, piece)?, i))
                    })
                    .min()
                    .map(|(_, i)| i)
            })
            .collect();
        if near.is_empty() {
            break;
        }
        for i in near {
            of[i].fate = TextFate::LeftOut;
        }
    }
    Ok(())
}

/// The notes of `texts` that fared otherwise than `said`, a record's:
/// those left out and those kept, each named, by source.
pub(crate) fn texts_said(texts: &[Text], said: &BTreeMap<String, TextFate>) -> Vec<Note> {
    let mut by: BTreeMap<(&str, TextFate), Vec<&Text>> = BTreeMap::new();
    for t in texts {
        if said.get(&t.path()) != Some(&t.fate) {
            by.entry((&t.source, t.fate)).or_default().push(t);
        }
    }
    by.into_iter()
        .map(|((source, fate), ts)| {
            let named: Vec<String> = ts
                .iter()
                .map(|t| format!("{:?} on {}", t.text, t.layer))
                .collect();
            let named = named.join(", ");
            let why = "whose font or value the source only names, so ryueda's outline of them isn't the source's";
            let note = match fate {
                TextFate::LeftOut => Note::warning(
                    Code::ImportFeatureDropped,
                    source,
                    "copper texts",
                    &format!("left out, and missing from this board's fabrication files: {named}. They are copper texts {why}, and as drawn here they would touch or crowd copper, a mask opening or the edge, or cut a net apart. Place each by hand where it fits (`board text add`)"),
                )
                .with("reason", APPROXIMATE),
                TextFate::Kept => Note::warning(
                    Code::ImportIgnored,
                    source,
                    "copper texts",
                    &format!("drawn in ryueda's own font, on the board and in its fabrication files: {named}. They are copper texts {why}; look at each before the board is made"),
                )
                .with("fields", ["text.font"]),
            };
            let texts: Vec<serde_json::Value> = ts
                .iter()
                .map(|t| {
                    let mut v = serde_json::json!({"text": t.text, "layer": t.layer, "why": t.why});
                    if fate == TextFate::Kept {
                        v["drawing"] = serde_json::json!(t.drawing);
                    }
                    v
                })
                .collect();
            note.with("count", ts.len()).with("texts", texts)
        })
        .collect()
}

/// How far an area may stick out of the copper its net has without it and
/// still add nothing: twice the bound fills and flattened arcs are held to.
pub const COVERED_NM: i64 = 2 * ryu_copper::fill::BOUND;

/// Rounds in which the nearest area to each piece a net gained goes out,
/// before all those kept on the board do.
const SPLIT_ROUNDS: usize = 4;

/// What becomes of a small area in a pour of its own net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fate {
    /// Over a void of the fill: copper the board would lose.
    Kept,
    /// On its net's own copper: it adds none.
    Covered,
    /// Over a void, on another net's pads, tracks or vias: the source drew
    /// their clearance.
    Shorts,
    /// Over a void, and the clearance the pour keeps from it cuts its net.
    Opens,
}

impl Fate {
    fn reason(self) -> &'static str {
        match self {
            Fate::Kept => "kept",
            Fate::Covered => "in_pour",
            Fate::Shorts => "would_short",
            Fate::Opens => "would_open",
        }
    }
}

/// Takes out of the plan each drawing in a pour of its own net that adds
/// no copper: within [`COVERED_NM`], all of it lies on what its net has
/// there without it, the pours as they fill, pads, tracks and vias. One
/// over a void of the fill is kept, being copper the board would lose,
/// unless it lies on another net's copper. A pour keeps its clearance from
/// a drawing, which holds no net, so the pours are filled again round
/// those kept: one no longer covered is kept too, and where a net falls
/// into more pieces than without them, the nearest goes out. Says how many
/// went, each reason apart, and how many stayed.
pub(crate) fn add_nothing(session: &Session, out: &mut Planned) -> Result<()> {
    let marked = std::mem::take(&mut out.in_pours);
    if marked.is_empty() {
        return Ok(());
    }
    let _s = crate::profile::stage("import.plan.in_pours");
    let view = super::carried::source_view(session, &out.writes, &out.blobs)?;
    let mut fates: Vec<(&InPour, Fate)> = marked.iter().map(|a| (a, Fate::Covered)).collect();
    fates.sort_by_key(|(a, _)| (&a.board, &a.drawing));
    for of in fates.chunk_by_mut(|a, b| a.0.board == b.0.board) {
        if let Some(b) = view.boards.get(&of[0].0.board) {
            let mut filled = out.filled.remove(&b.id);
            settle(&view, b, of, &mut filled);
            out.filled.extend(filled.map(|f| (b.id.clone(), f)));
        }
    }
    let gone: BTreeSet<String> = fates
        .iter()
        .filter(|(_, f)| *f != Fate::Kept)
        .map(|(a, _)| a.path())
        .collect();
    let mut said: BTreeMap<(&str, Fate), usize> = BTreeMap::new();
    for (a, f) in &fates {
        *said.entry((&a.source, *f)).or_default() += 1;
    }
    for ((source, fate), n) in said {
        let why = match fate {
            Fate::Kept => {
                out.notes.push(
                    Note::warning(
                        Code::ImportIgnored,
                        source,
                        "areas in pours",
                        &format!("{n} of the small copper areas lie in a pour of their own net but over a void in its fill: kept as copper drawings, which the pour keeps its clearance from"),
                    )
                    .with("fields", ["area.pour"])
                    .with("count", n),
                );
                continue;
            }
            Fate::Covered => {
                "lie on copper their own net has there, a pour's fill among it: left out, as they add none"
            }
            Fate::Shorts => {
                "lie over a void of their own net's pour and on another net's copper: left out, as they would short the two"
            }
            Fate::Opens => {
                "lie over a void of their own net's pour, whose clearance from them would cut a net apart: left out"
            }
        };
        out.notes.push(
            Note::warning(
                Code::ImportFeatureDropped,
                source,
                &format!("{} features", fate.reason()),
                &format!("{n} of the small copper areas {why}"),
            )
            .with("layer", "copper")
            .with("reason", fate.reason())
            .with("count", n),
        );
    }
    out.writes
        .0
        .retain(|(p, t)| t.is_none() || !gone.contains(p));
    Ok(())
}

/// Settles one board's areas, every one left out to begin with, its last
/// build left in `filled`.
fn settle(view: &Project, b: &BoardFiles, of: &mut [(&InPour, Fate)], filled: &mut Option<Filled>) {
    let connected = |of: &[(&InPour, Fate)], filled: &mut Option<Filled>| {
        let mut b = b.clone();
        for (a, f) in of {
            if *f != Fate::Kept {
                b.drawings.remove(&a.drawing);
            }
        }
        Filled::build(view, &b, filled.as_ref()).map(|s| {
            let c = connect(b.id.as_str(), &s);
            *filled = Some(Filled::of(s));
            c
        })
    };
    let graphic = |a: &InPour| {
        b.drawings
            .get(&a.drawing)
            .and_then(|l| l.item.as_ref().ok())
    };
    // A board that can't be built is judged by the writes' check.
    let Ok(first) = connected(of, filled) else {
        return;
    };
    of.par_iter_mut().for_each(|(a, f)| {
        if let Some(g) = graphic(a)
            && !on_copper(g, &a.net, &first.built)
        {
            *f = if on_another(g, &a.net, &first) {
                Fate::Shorts
            } else {
                Fate::Kept
            };
        }
    });
    let mut round = 0;
    while of.iter().any(|(_, f)| *f == Fate::Kept) {
        let Ok(now) = connected(of, filled) else {
            return;
        };
        let bared: Vec<bool> = of
            .par_iter()
            .map(|(a, f)| {
                *f == Fate::Covered && graphic(a).is_some_and(|g| !on_copper(g, &a.net, &now.built))
            })
            .collect();
        let split = cut_off(&first, &now);
        if split.is_empty() && !bared.contains(&true) {
            return;
        }
        round += 1;
        let mut out: BTreeSet<usize> = BTreeSet::new();
        for piece in &split {
            let kept = of.iter().enumerate().filter(|(_, x)| x.1 == Fate::Kept);
            if round > SPLIT_ROUNDS {
                out.extend(kept.map(|(i, _)| i));
            } else {
                out.extend(
                    kept.filter_map(|(i, (a, _))| Some((away(graphic(a)?, piece)?, i)))
                        .min()
                        .map(|(_, i)| i),
                );
            }
        }
        for (x, bare) in of.iter_mut().zip(bared) {
            if bare {
                x.1 = Fate::Kept;
            }
        }
        for i in out {
            of[i].1 = Fate::Opens;
        }
    }
}

/// The pieces nets have in `now` beyond those they had in `first`: where
/// one island's points are now on several, the points of each but the
/// largest.
fn cut_off(first: &Connectivity, now: &Connectivity) -> Vec<Vec<ryu_board::geom::Point>> {
    let was: BTreeMap<&str, _> = first
        .report
        .opens
        .iter()
        .map(|o| (o.net.as_str(), o))
        .collect();
    let at: BTreeMap<&Key, _> = now
        .built
        .layout
        .points
        .iter()
        .map(|p| (&p.key, p.at))
        .collect();
    let mut out = Vec::new();
    for o in &now.report.opens {
        let had = was.get(o.net.as_str());
        if had.is_some_and(|w| w.islands.len() >= o.islands.len()) {
            continue;
        }
        let before = |k: &Key| {
            had.and_then(|w| w.islands.iter().position(|(_, ks)| ks.contains(k)))
                .unwrap_or(0)
        };
        let mut from: BTreeMap<usize, Vec<&Vec<Key>>> = BTreeMap::new();
        for (_, ks) in &o.islands {
            if let Some(k) = ks.first() {
                from.entry(before(k)).or_default().push(ks);
            }
        }
        for mut parts in from.into_values() {
            parts.sort_by_key(|ks| std::cmp::Reverse(ks.len()));
            out.extend(
                parts[1..]
                    .iter()
                    .map(|ks| ks.iter().filter_map(|k| at.get(k).copied()).collect()),
            );
        }
    }
    out
}

/// How far drawing `g`'s box is from the nearest of `points`, squared.
fn away(g: &crate::footprint::Graphic, points: &[ryu_board::geom::Point]) -> Option<i128> {
    let at = crate::board::drawing::shape(g)?.0.bounds()?;
    let gap = |p: i64, lo: i64, hi: i64| i128::from((lo - p).max(p - hi).max(0));
    points
        .iter()
        .map(|p| gap(p.x, at.min.x, at.max.x).pow(2) + gap(p.y, at.min.y, at.max.y).pow(2))
        .min()
}

/// Whether drawing `g` touches a pad, track or via of a net but `net`.
fn on_another(g: &crate::footprint::Graphic, net: &str, c: &Connectivity) -> bool {
    let Some(layer) = c.built.layers.iter().position(|l| *l == g.layer) else {
        return false;
    };
    let Some((shape, _)) = crate::board::drawing::shape(g) else {
        return false;
    };
    let body = Body::of_shape(&shape, &BodyOptions::default());
    c.copper
        .bodies()
        .near_body(layer, &body, 1)
        .into_iter()
        .filter(|x| !matches!(x.key, Key::Pour { .. }))
        .filter(|x| {
            c.built
                .layout
                .items
                .get(&x.key)
                .and_then(|i| i.net.as_deref())
                .is_some_and(|n| n != net)
        })
        .any(|x| {
            c.copper
                .bodies()
                .body(&x.key)
                .is_some_and(|b| measure::touches(b, &body) != Verdict::No)
        })
}

/// Whether drawing `g` lies on the copper `net` has in `b`, within
/// [`COVERED_NM`].
fn on_copper(g: &crate::footprint::Graphic, net: &str, b: &crate::board::layout::Built) -> bool {
    use ryu_copper::poly::{self, FlattenOptions};
    let opts = FlattenOptions::new(ryu_copper::fill::BOUND);
    let Some(layer) = b.layers.iter().position(|l| *l == g.layer) else {
        return false;
    };
    let Some((shape, _)) = crate::board::drawing::shape(g) else {
        return false;
    };
    let me = poly::shrink(
        &poly::merge_layer(&poly::flatten_shape(&shape, &opts), &[]),
        COVERED_NM,
        &opts,
    );
    let Some(at) = me.bounds() else {
        return true;
    };
    let beside: Vec<_> = b
        .layout
        .items
        .values()
        .filter(|i| i.layer == layer && i.net.as_deref() == Some(net))
        .filter(|i| {
            i.shape.bounds().is_some_and(|x| {
                x.min.x <= at.max.x
                    && at.min.x <= x.max.x
                    && x.min.y <= at.max.y
                    && at.min.y <= x.max.y
            })
        })
        .collect();
    let had = beside.iter().fold(poly::Polygons::default(), |all, i| {
        poly::union(
            &all,
            &poly::merge_layer(&poly::flatten_shape(&i.shape, &opts), &[]),
        )
    });
    poly::difference(&me, &had).is_empty()
}

/// The source's copper it touches isn't here as the source has it.
pub const EDITED: &str = "copper_edited";
/// It would touch another net's copper here.
pub const SHORT: &str = "would_short";

/// A copper drawing left out: its layer (`copper.top`) and why.
pub type Out = (String, &'static str);

/// Which of `new`, the paths of files an update adds, are copper drawings
/// to leave out of `here` (the project as the update leaves it without
/// them), judged by `source` (the project as the source plans it), by
/// path. A board the project doesn't have takes them all.
pub fn left_out(
    source: &Project,
    here: &Project,
    new: &BTreeSet<&str>,
) -> Result<BTreeMap<String, Out>> {
    let mut out = BTreeMap::new();
    for (bid, sb) in &source.boards {
        let fresh: Vec<(String, String, String)> = sb
            .drawings
            .iter()
            .filter_map(|(id, l)| {
                let layer = &l.item.as_ref().ok()?.layer;
                crate::board::drawing::copper(layer)?;
                let path = bf::route_path(bid, bf::DRAWINGS, id);
                new.contains(path.as_str())
                    .then(|| (path, id.to_string(), layer.clone()))
            })
            .collect();
        let Some(hb) = here.boards.get(bid).filter(|_| !fresh.is_empty()) else {
            continue;
        };
        let theirs = connect(bid.as_str(), &crate::board::shapes::build(source, sb)?);
        // A board that can't be built here says nothing of its copper.
        let ours = crate::board::shapes::build(here, hb)
            .ok()
            .map(|s| connect(bid.as_str(), &s));
        let same: BTreeSet<String> = sb
            .pours
            .iter()
            .filter(|(id, l)| as_here(l, hb.pours.get(*id)))
            .map(|(id, _)| id.to_string())
            .collect();
        let moved = pours_moved(sb, hb, theirs.built.layers.len());
        let nets: Vec<BTreeSet<String>> = {
            let of = IslandNets::new(&theirs);
            fresh
                .iter()
                .map(|(_, id, layer)| {
                    key_of(&theirs, id, layer).map_or_else(BTreeSet::new, |k| of.on(&k))
                })
                .collect()
        };
        let why: Vec<Option<&'static str>> = fresh
            .par_iter()
            .zip(&nets)
            .map(|((_, id, layer), nets)| {
                let Some(ours) = &ours else {
                    return Some(EDITED);
                };
                let k = key_of(&theirs, id, layer)?;
                judge(&theirs, ours, (&moved, &same), &k, nets, new, bid.as_str())
            })
            .collect();
        for ((path, _, layer), why) in fresh.into_iter().zip(why) {
            if let Some(why) = why {
                out.insert(path, (layer, why));
            }
        }
    }
    Ok(out)
}

/// The key of drawing `id` on copper layer `layer`.
fn key_of(c: &Connectivity, id: &str, layer: &str) -> Option<Key> {
    let layer = c.built.layers.iter().position(|l| l == layer)?;
    Some(Key::Drawing {
        id: id.to_owned(),
        layer: u8::try_from(layer).ok()?,
    })
}

/// Whether the project holds a pour as the source has it.
fn as_here(source: &Loaded<Pour>, here: Option<&Loaded<Pour>>) -> bool {
    matches!((&source.item, here.map(|h| &h.item)), (Ok(a), Some(Ok(b))) if a == b)
}

/// A pour of the source's that isn't here as the source has it: its layer,
/// net and outline (`None` the whole board's).
type Moved = (Option<usize>, String, Option<Body>);

/// `n` is the source's copper count.
fn pours_moved(sb: &BoardFiles, hb: &BoardFiles, n: usize) -> Vec<Moved> {
    sb.pours
        .iter()
        .filter_map(|(id, l)| {
            let p = l.item.as_ref().ok()?;
            if as_here(l, hb.pours.get(id)) {
                return None;
            }
            let body = p.contour.as_ref().and_then(|c| {
                let c = crate::board::outline::contour(c).ok()?;
                let shape = ryu_board::shape::Shape::regions(
                    ryu_board::model::Polarity::Positive,
                    [ryu_board::geom::Region::solid(c)],
                );
                Some(Body::of_shape(&shape, &BodyOptions::default()))
            });
            Some((p.layer.index(n), p.net.clone(), body))
        })
        .collect()
}

/// Why drawing `k`, whose island in the source is on `nets`, stays out;
/// `None` when it comes in.
fn judge(
    theirs: &Connectivity,
    ours: &Connectivity,
    (moved, same): (&[Moved], &BTreeSet<String>),
    k: &Key,
    nets: &BTreeSet<String>,
    new: &BTreeSet<&str>,
    board: &str,
) -> Option<&'static str> {
    let Key::Drawing { layer, .. } = k else {
        return None;
    };
    let layer = usize::from(*layer);
    let bodies = theirs.copper.bodies();
    let body = bodies.body(k)?;
    // The source's copper it joins, here as the source has it. Copper on
    // no net joins nothing, so where it lies is all that is asked of it.
    if !nets.is_empty() {
        let mut beside = BTreeSet::new();
        for i in 0..theirs.copper.pieces(k) {
            for n in theirs.copper.contacts(&Node::Piece(k.clone(), i)) {
                if let Node::Piece(x, _) = n {
                    beside.insert(x);
                }
            }
        }
        let fresh = |x: &Key| match x {
            Key::Drawing { id, .. } => crate::id::Id::parse(board, "board")
                .and_then(|b| Ok((b, crate::id::Id::parse(id, "drawing")?)))
                .is_ok_and(|(b, d)| new.contains(bf::route_path(&b, bf::DRAWINGS, &d).as_str())),
            _ => false,
        };
        let edited = beside
            .iter()
            .filter(|x| !fresh(x))
            .any(|x| theirs.copper.item(x) != ours.copper.item(x));
        // A pour keeps clear of a drawing, so none is among those: its own
        // net's pours are asked by their outlines.
        let poured = moved.iter().any(|(l, net, b)| {
            *l == Some(layer)
                && nets.contains(net)
                && b.as_ref()
                    .is_none_or(|b| measure::touches(b, body) != Verdict::No)
        });
        if edited || poured {
            return Some(EDITED);
        }
    }
    let of = IslandNets::new(ours);
    let short = ours
        .copper
        .bodies()
        .near_body(layer, body, 1)
        .into_iter()
        // A pour keeps clear of a drawing: the source's own fills where the
        // area will lie until it does. Another net's pour the user drew or
        // moved there is an edit, which only copper of no net may cut.
        .filter(|x| match &x.key {
            Key::Pour { id, .. } => !nets.is_empty() && !same.contains(id),
            _ => true,
        })
        .filter(|x| {
            ours.copper
                .bodies()
                .body(&x.key)
                .is_some_and(|b| measure::touches(b, body) != Verdict::No)
        })
        .any(|x| !of.on(&x.key).is_subset(nets));
    short.then_some(SHORT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::record::Options;
    use ryu_session::job::Job;

    /// #2348: a board built from the build before it is the board built
    /// from nothing, whichever areas went in between; and an import fills
    /// a new board's pours from nothing once, before its via-in-pad step
    /// and its check.
    #[test]
    fn a_planned_board_built_from_its_last_build_is_a_fresh_one() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/ipc2581/allegro-small.xml");
        let text = std::fs::read_to_string(data).unwrap();
        let area = |[x, y, r, t]: [f64; 4]| {
            format!(
                r#"<Set net="GND"><Features><Contour><Polygon><PolyBegin x="{x}" y="{y}"/><PolyStepSegment x="{r}" y="{y}"/><PolyStepSegment x="{r}" y="{t}"/><PolyStepSegment x="{x}" y="{t}"/><PolyStepSegment x="{x}" y="{y}"/></Polygon></Contour></Features></Set>"#
            )
        };
        // On the fill, over a void, on another net's pad and across a
        // thermal's spokes (`tests/import_cadence.rs`).
        let areas = [
            [0.3, 0.2, 0.35, 0.25],
            [1.49, 0.783, 1.5, 0.8],
            [1.49, 0.77, 1.5, 0.8],
            [1.6, 0.7, 1.65, 0.75],
        ]
        .map(area)
        .concat();
        let bottom = r#"<LayerFeature layerRef="BOTTOM">"#;
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("poured.xml");
        let with = text.replacen(bottom, &format!("{bottom}{areas}"), 1);
        std::fs::write(&source, with).unwrap();
        let root = dir.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        crate::server::init(&root, None, false).unwrap();
        let mut s = Session::open(&root).unwrap();

        let (m, _) = crate::ipc2581::read(&source, &Job::default()).unwrap();
        let name = Id::parse("poured", "name").unwrap();
        let mut plan = crate::import::write::plan(&s, &name, &m, &Options::default()).unwrap();
        assert_eq!(plan.filled.len(), 1);
        let (bid, filled) = plan.filled.pop_first().unwrap();
        let view = crate::import::carried::source_view(&s, &plan.writes, &plan.blobs).unwrap();
        let b = &view.boards[&bid];
        assert!(!b.pours.is_empty());
        let drawn = |s: &BoardShapes| {
            let pours: Vec<_> = s
                .pours
                .iter()
                .map(|p| {
                    (
                        &p.id,
                        p.layer,
                        &p.polygons,
                        &p.regions,
                        &p.places,
                        &p.thermals,
                    )
                })
                .collect();
            format!("{:?} {:?} {:?} {pours:?}", s.layers, s.holes, s.notices)
        };
        let fresh = drawn(&shapes::build(&view, b).unwrap());
        assert_eq!(
            drawn(&Filled::build(&view, b, Some(&filled)).unwrap()),
            fresh
        );
        // With every drawing gone, and back again.
        let mut bare = b.clone();
        bare.drawings = Default::default();
        let less = Filled::build(&view, &bare, Some(&filled)).unwrap();
        assert_eq!(drawn(&less), drawn(&shapes::build(&view, &bare).unwrap()));
        let back = Filled::build(&view, b, Some(&Filled::of(less))).unwrap();
        assert_eq!(drawn(&back), fresh);

        BUILDS.with(|c| c.borrow_mut().clear());
        let ask = crate::import::request::Ask {
            path: source,
            ..Default::default()
        };
        crate::import::request::design(&mut s, &ask, None, &Job::default()).unwrap();
        let builds = BUILDS.with(|c| c.borrow().clone());
        assert!(builds.len() > 2, "{builds:?}");
        assert!(
            !builds[0] && builds[1..].iter().all(|from| *from),
            "{builds:?}"
        );
    }
}
