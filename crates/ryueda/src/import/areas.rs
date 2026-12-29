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
use crate::error::Result;
use crate::library::Loaded;
use crate::project::Project;
use rayon::prelude::*;
use ryu_copper::connect::Node;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use std::collections::{BTreeMap, BTreeSet};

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
