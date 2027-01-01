//! A board's connectivity: `ryu-copper`'s islands over the board's
//! layout, compared with the design's own netlist (one point per pad), and
//! for each open net the connections an agent draws next.

use super::kept::{Courtyards, PadBodies};
use super::layout::{self, Built, Key};
use super::pour::PourInfo;
use super::shapes::{BoardShapes, FlashedCopper, Obj, ObjShapes, Pieces};
use rayon::prelude::*;
use ryu_board::geom::{Point, Rect};
use ryu_copper::connect::{Copper, IslandId, IslandView, Landing, Node, Placement};
use ryu_copper::layout::{Hole, Item, NetPoint};
use ryu_copper::measure::{Body, BodyOptions, Distance};
use ryu_copper::netlist::{self, Open, Report};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// What an [`Connectivity::apply`] changed: the layout keys, and their
/// references before and after.
#[derive(Clone, Debug, Default)]
pub struct Changed {
    pub keys: BTreeSet<Key>,
    pub refs: BTreeSet<String>,
    /// The boxes the copper edit marked: every changed body's or hole's,
    /// before and after (ryueda 21.C: the controlled nets they meet are
    /// judged again).
    pub marks: Vec<Rect>,
    /// The keys the copper noted changed (re-resolved by a neighbour's
    /// edit among them), for the pour gaps an edit keeps (plan 1478
    /// addendum 7).
    pub(crate) resolved: BTreeSet<Key>,
}

/// A board's copper, connected and compared.
#[derive(Clone)]
pub struct Connectivity {
    pub built: Built,
    pub copper: Copper<Key>,
    /// The nodes each of the layout's points landed on, in the points'
    /// order (ryueda 7.E: kept while no edit comes near them).
    pub landed: Vec<Landing<Key>>,
    /// Where each of the layout's points landed, in the points' order.
    pub placed: Vec<Placement<Key>>,
    pub report: Report<Key>,
    /// The compare kept for the next edit (ryueda 21.C, #1129).
    pub(crate) compare: netlist::Compare<Key>,
    /// Every island, kept across edits (ryueda 21.C, #1127): what the
    /// check's rules read instead of building `Copper::islands` again.
    pub view: IslandView<Key>,
    /// The open nets' measures, kept across edits (ryueda 21.C).
    pub measured: Measured,
    /// The pads' mask openings and surface copper as bodies, kept across
    /// edits (ryueda 21.C).
    pub pads: PadBodies,
    /// The courtyards as bodies, kept across edits (ryueda 21.C).
    pub courtyards: Courtyards,
}

/// An unrouted connection: the nearest pair of pieces between two islands
/// of an open net.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub a: (Key, u32),
    pub b: (Key, u32),
    pub distance: Distance,
}

/// Board `board`'s copper from its shapes.
pub fn connect(board: &str, s: &BoardShapes) -> Connectivity {
    let built = layout::build(board, s);
    let copper = Copper::new(&built.layout, BodyOptions::default());
    let landed: Vec<Landing<Key>> = built
        .layout
        .points
        .par_iter()
        .map(|p| copper.land(p.at, p.side))
        .collect();
    let placed: Vec<Placement<Key>> = landed.iter().map(|l| copper.placement_of(l)).collect();
    let mut compare = netlist::Compare::default();
    let view = IslandView::new(&copper);
    let report = compare.apply(
        &view,
        &copper,
        &built.layout.points,
        &placed,
        &BTreeSet::new(),
    );
    Connectivity {
        built,
        copper,
        landed,
        placed,
        report,
        compare,
        view,
        measured: Measured::default(),
        pads: PadBodies::new(&s.pads),
        courtyards: Courtyards::new(&s.courtyards),
    }
}

/// What an update changed, by object (ryueda 7.E): the pieces before and
/// after, and the pours before. The layout is edited for the objects
/// whose pieces changed and the pours that differ, never built whole.
pub struct Delta<'a> {
    pub was: &'a Pieces,
    pub now: &'a Pieces,
    pub old_pours: &'a [PourInfo],
    /// The vias and pads the shapes before left copper out of (ryueda
    /// 25.A): a changed object's are put as flashed, not as its pieces
    /// hold them. `None` when nothing was left out.
    pub old_flashed: Option<&'a FlashedCopper>,
    /// The vias and pads whose flashed layers the edit moved, put either
    /// side whether or not their own object changed.
    pub reflashed: &'a [super::shapes::Reflashed],
}

/// The items and holes of one side of a delta's changed objects.
#[derive(Default)]
struct Part {
    items: BTreeMap<Key, Item>,
    holes: BTreeMap<Key, Hole>,
}

impl Part {
    /// The piece's items and holes; a via or pad `flashed` holds put as
    /// flashed there (ryueda 25.A), every other as the piece holds it.
    fn of_piece(&mut self, n: usize, p: &ObjShapes, flashed: Option<&FlashedCopper>) {
        match flashed {
            None => layout::put_items(n, &p.pads, &p.tracks, &p.vias, &mut self.items),
            Some(f) => {
                let vias: Vec<super::shapes::ViaInfo> = p
                    .vias
                    .iter()
                    .map(|v| f.vias.get(&v.id).unwrap_or(v).clone())
                    .collect();
                let pads: Vec<super::shapes::PadInfo> = p
                    .pads
                    .iter()
                    .map(|pd| {
                        f.pads
                            .get(&(pd.occurrence.clone(), pd.pad.clone()))
                            .unwrap_or(pd)
                            .clone()
                    })
                    .collect();
                layout::put_items(n, &pads, &p.tracks, &vias, &mut self.items);
            }
        }
        layout::put_graphics(n, &p.copper_graphics, &mut self.items);
        layout::put_holes(n, &p.holes, &mut self.holes);
    }

    /// One re-flashed via or pad on this side: as `flashed` holds it, else
    /// as its object's piece in `pieces` does (all its copper), else none
    /// (its object isn't on this side).
    fn of_reflashed(
        &mut self,
        n: usize,
        r: &super::shapes::Reflashed,
        flashed: Option<&FlashedCopper>,
        pieces: &Pieces,
    ) {
        let piece = pieces.by.get(&r.obj).map(|(_, p)| p);
        let via = r.via.as_ref().and_then(|id| {
            flashed
                .and_then(|f| f.vias.get(id))
                .or_else(|| piece.and_then(|p| p.vias.iter().find(|v| &v.id == id)))
        });
        let pad = r.pad.as_ref().and_then(|k| {
            flashed.and_then(|f| f.pads.get(k)).or_else(|| {
                piece.and_then(|p| p.pads.iter().find(|x| x.occurrence == k.0 && x.pad == k.1))
            })
        });
        let vias: Vec<super::shapes::ViaInfo> = via.cloned().into_iter().collect();
        let pads: Vec<super::shapes::PadInfo> = pad.cloned().into_iter().collect();
        layout::put_items(n, &pads, &[], &vias, &mut self.items);
    }
}

impl Connectivity {
    /// This connectivity carried to `s` (ryueda 7.E): the copper edited
    /// from the old layout to the new one, the net points placed and
    /// compared again. Equal to `connect(board, s)`. `None`, unchanged,
    /// when the layers differ (a stackup change): build anew.
    pub fn apply(&mut self, board: &str, s: &BoardShapes) -> Option<Changed> {
        self.apply_delta(board, s, None)
    }

    /// [`Self::apply`], told by `delta` which objects changed: only their
    /// layout is built and compared, and only the net points near copper
    /// that changed are placed again (the rest keep their landings, read
    /// as islands anew).
    pub fn apply_delta(
        &mut self,
        board: &str,
        s: &BoardShapes,
        delta: Option<&Delta>,
    ) -> Option<Changed> {
        let n = s.n();
        let stage = crate::profile::stage("apply.build");
        let (layers, names) = layout::layers_of(n);
        if layers != self.built.layout.layers {
            return None;
        }
        // Each changed key's item or hole before and after (`None`: none).
        type Diff<T> = BTreeMap<Key, (Option<T>, Option<T>)>;
        let mut items: Diff<Item> = BTreeMap::new();
        let mut holes: Diff<Hole> = BTreeMap::new();
        let mut pads_gone: Vec<(String, String)> = Vec::new();
        let mut pads_new: Vec<((String, String), layout::PadName)> = Vec::new();
        let mut pad_infos: Vec<&super::shapes::PadInfo> = Vec::new();
        let mut yards_gone: Vec<&str> = Vec::new();
        let mut yards_new: Vec<&super::shapes::CourtyardInfo> = Vec::new();
        let rebuilt = match delta {
            Some(d) => {
                let (mut before, mut after) = (Part::default(), Part::default());
                // The objects whose hash moved, from the chunks the
                // write copied (21.C): those shared hold every other.
                let objs: BTreeSet<&Obj> = d
                    .was
                    .by
                    .pairs(&d.now.by)
                    .into_iter()
                    .filter(|(_, a, b)| a.map(|x| &x.0) != b.map(|x| &x.0))
                    .map(|(k, _, _)| k)
                    .collect();
                let flashed_now = FlashedCopper::of(s);
                let flashed_was = d.old_flashed;
                for r in d.reflashed {
                    before.of_reflashed(n, r, flashed_was, d.was);
                    after.of_reflashed(n, r, flashed_now.as_ref(), d.now);
                }
                for o in objs {
                    if let Some((_, p)) = d.was.by.get(o) {
                        before.of_piece(n, p, flashed_was);
                        yards_gone.extend(p.courtyards.iter().map(|x| x.occurrence.as_str()));
                        pads_gone.extend(
                            p.pads
                                .iter()
                                .map(|pd| (pd.occurrence.clone(), pd.pad.clone())),
                        );
                    }
                    if let Some((_, p)) = d.now.by.get(o) {
                        after.of_piece(n, p, flashed_now.as_ref());
                        pad_infos.extend(&p.pads);
                        yards_new.extend(&p.courtyards);
                        pads_new.extend(p.pads.iter().map(|pd| {
                            (
                                (pd.occurrence.clone(), pd.pad.clone()),
                                layout::PadName::of(pd),
                            )
                        }));
                    }
                }
                let by_id = |ps: &[PourInfo]| -> BTreeMap<String, usize> {
                    ps.iter()
                        .enumerate()
                        .map(|(i, f)| (f.id.to_string(), i))
                        .collect()
                };
                let (was, now) = (by_id(d.old_pours), by_id(&s.pours));
                let ids: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
                for id in ids {
                    let a = was.get(id).map(|&i| &d.old_pours[i]);
                    let b = now.get(id).map(|&i| &s.pours[i]);
                    // The same pour refilled: only the places whose
                    // region isn't the last fill's `Arc` (21.C). Another
                    // net or layer changes every item: put whole.
                    if let (Some(f), Some(g)) = (a, b)
                        && f.net == g.net
                        && f.layer == g.layer
                    {
                        layout::put_pour_changed(f, g, &mut before.items, &mut after.items);
                        continue;
                    }
                    if let Some(f) = a {
                        layout::put_pour(f, &mut before.items);
                    }
                    if let Some(f) = b {
                        layout::put_pour(f, &mut after.items);
                    }
                }
                for (k, it) in before.items {
                    items.insert(k, (Some(it), None));
                }
                for (k, it) in after.items {
                    items.entry(k).or_insert((None, None)).1 = Some(it);
                }
                for (k, h) in before.holes {
                    holes.insert(k, (Some(h), None));
                }
                for (k, h) in after.holes {
                    holes.entry(k).or_insert((None, None)).1 = Some(h);
                }
                items.retain(|_, (a, b)| a != b);
                holes.retain(|_, (a, b)| a != b);
                None
            }
            None => {
                let built = layout::build(board, s);
                let (old, new) = (&self.built.layout, &built.layout);
                for (k, it) in &old.items {
                    if new.items.get(k) != Some(it) {
                        items.insert(k.clone(), (Some(it.clone()), new.items.get(k).cloned()));
                    }
                }
                for (k, it) in &new.items {
                    if !old.items.contains_key(k) {
                        items.insert(k.clone(), (None, Some(it.clone())));
                    }
                }
                for (k, h) in &old.holes {
                    if new.holes.get(k) != Some(h) {
                        holes.insert(k.clone(), (Some(h.clone()), new.holes.get(k).cloned()));
                    }
                }
                for (k, h) in &new.holes {
                    if !old.holes.contains_key(k) {
                        holes.insert(k.clone(), (None, Some(h.clone())));
                    }
                }
                Some(built)
            }
        };
        let mut keys: BTreeSet<Key> = items.keys().chain(holes.keys()).cloned().collect();
        drop(stage);
        // Every item and hole of an island holding a changed key, before
        // and after, with that island's ID and claims: those that differ
        // are changed too (a net joined or split, an island renamed).
        let stage = crate::profile::stage("apply.diff");
        let node = |l: &ryu_copper::layout::Layout<Key>, k: &Key| {
            if l.holes.contains_key(k) {
                Node::Hole(k.clone())
            } else {
                Node::Piece(k.clone(), 0)
            }
        };
        type Seen = BTreeMap<Key, (IslandId<Key>, Vec<String>)>;
        let read = |copper: &Copper<Key>,
                    l: &ryu_copper::layout::Layout<Key>,
                    ks: &mut dyn Iterator<Item = Key>|
         -> Seen {
            let mut seen = Seen::new();
            let mut done: BTreeSet<IslandId<Key>> = BTreeSet::new();
            for k in ks {
                if seen.contains_key(&k) {
                    continue;
                }
                let Some(isl) = copper.island(&node(l, &k)) else {
                    continue;
                };
                if !done.insert(isl.id.clone()) {
                    continue;
                }
                for x in isl.items.iter().chain(&isl.holes) {
                    seen.insert(x.clone(), (isl.id.clone(), isl.claims.clone()));
                }
            }
            seen
        };
        let before = {
            let old = &self.built.layout;
            read(
                &self.copper,
                old,
                &mut keys
                    .iter()
                    .filter(|k| old.items.contains_key(*k) || old.holes.contains_key(*k))
                    .cloned(),
            )
        };
        let mut refs: BTreeSet<String> = keys.iter().map(|k| self.built.reference(k)).collect();
        drop(stage);
        // The layout carried over: rebuilt whole, or edited by key.
        let stage = crate::profile::stage("apply.layout");
        let old_points = match rebuilt {
            Some(built) => {
                self.pads = PadBodies::new(&s.pads);
                self.courtyards = Courtyards::new(&s.courtyards);
                std::mem::replace(&mut self.built, built).layout.points
            }
            None => {
                self.pads.edit(&pads_gone, pad_infos);
                self.courtyards.edit(yards_gone, yards_new);
                // The keys whose reference may change: those edited, and
                // the pads whose reference the pads' map renames. Out of
                // the reference index now, back in once edited.
                let mut renamed: BTreeSet<Key> =
                    items.keys().chain(holes.keys()).cloned().collect();
                for (occ, pad) in pads_gone.iter().chain(pads_new.iter().map(|(k, _)| k)) {
                    renamed.extend(self.built.pad_keys(occ, pad));
                }
                for k in &renamed {
                    self.built.unindex_key(k);
                }
                let l = &mut self.built.layout;
                let used = &mut self.built.used;
                let nl = l.layers.len();
                for (k, (_, b)) in &items {
                    let was = match b {
                        Some(it) => {
                            if let Some(i) = layout::uses(it, nl) {
                                used[i] += 1;
                            }
                            l.items.insert(k.clone(), it.clone())
                        }
                        None => l.items.remove(k),
                    };
                    if let Some(i) = was.as_ref().and_then(|it| layout::uses(it, nl)) {
                        used[i] -= 1;
                    }
                }
                for (k, (_, b)) in &holes {
                    match b {
                        Some(h) => l.holes.insert(k.clone(), h.clone()),
                        None => l.holes.remove(k),
                    };
                }
                for k in &pads_gone {
                    self.built.pads.remove(k);
                }
                self.built.pads.extend(pads_new);
                let renamed_board = self.built.board != board;
                self.built.board = board.to_owned();
                self.built.layers = names;
                // ryueda 16.C: a pour made whole or not changes its kind.
                self.built.planes = s
                    .pours
                    .iter()
                    .filter(|f| f.whole)
                    .map(|f| f.id.as_str().to_owned())
                    .collect();
                // ryueda 16.E: a jumper's state or groups.
                self.built.ties = s.ties.clone();
                if renamed_board {
                    // Every reference names the board.
                    self.built.by_ref.clear();
                    renamed = self
                        .built
                        .layout
                        .items
                        .keys()
                        .chain(self.built.layout.holes.keys())
                        .cloned()
                        .collect();
                }
                for k in &renamed {
                    if self.built.layout.items.contains_key(k)
                        || self.built.layout.holes.contains_key(k)
                    {
                        self.built.index_key(k);
                    }
                }
                std::mem::replace(
                    &mut self.built.layout.points,
                    layout::points_of(n, &s.pads, &s.holes),
                )
            }
        };
        drop(stage);
        // The copper edited as `Copper::apply_layout` does: holes and
        // items gone or changed out, then items and holes in.
        // An item whose net alone changed (a via's or track's `edit --net`,
        // a rekey) only has its claim set (ryueda 15.B): connectivity is
        // geometry alone, so nothing resolves again and nothing is marked.
        // Before, a via's re-net re-resolved every cluster its hole joined.
        let stage = crate::profile::stage("apply.copper");
        self.copper.mark_changes();
        // The items whose claim alone was set: their islands' claims are
        // read again by the kept view (ryueda 21.C), though the copper
        // marks nothing.
        let mut claimed: BTreeSet<Key> = BTreeSet::new();
        items.retain(|k, (a, b)| match (a, b) {
            (Some(a), Some(b)) if a.layer == b.layer && a.shape == b.shape => {
                let set = self.copper.set_claim(k, b.net.clone());
                if set {
                    claimed.insert(k.clone());
                }
                !set
            }
            _ => true,
        });
        // Holes out before items and in after them, as
        // `Copper::apply_layout` does (ryueda 21.D, #1277): a via's drill
        // alone, without the pad that holds it, is hard, and the plane it
        // touches resolved only to go back to plain when the pad came
        // (100 to 490 ms a route with a via on the RP2040).
        for (k, (a, _)) in &holes {
            if a.is_some() {
                self.copper.remove_hole(k);
            }
        }
        for (k, (a, _)) in &items {
            if a.is_some() {
                self.copper.remove_item(k);
            }
        }
        for (k, (_, b)) in &items {
            if let Some(it) = b {
                self.copper.insert_item(k.clone(), it.clone());
            }
        }
        for (k, (_, b)) in &holes {
            if let Some(h) = b {
                self.copper.insert_hole(k.clone(), h.clone());
            }
        }
        let marks = self.copper.take_marks();
        let changed = self.copper.take_changed();
        drop(stage);
        let stage = crate::profile::stage("apply.read");
        let new = &self.built.layout;
        let mut again = keys
            .iter()
            .filter(|k| new.items.contains_key(*k) || new.holes.contains_key(*k))
            .cloned()
            .chain(before.keys().cloned())
            .collect::<Vec<_>>()
            .into_iter();
        let after = read(&self.copper, new, &mut again);
        for (k, was) in &before {
            if after.get(k) != Some(was) {
                refs.insert(self.built.reference(k));
                keys.insert(k.clone());
            }
        }
        for (k, now) in &after {
            if before.get(k) != Some(now) {
                keys.insert(k.clone());
            }
        }
        // An item a hole now cuts, or no longer does, has other copper with
        // no edit of its own: what names it is judged again (#2166). A
        // pour's gaps are kept apart, by `resolved` below.
        keys.extend(self.copper.take_recut(|k| !matches!(k, Key::Pour { .. })));
        refs.extend(keys.iter().map(|k| self.built.reference(k)));
        drop(stage);
        // A point lands again only when it moved or an edit marked a box
        // holding it; every landing is read as islands anew.
        let stage = crate::profile::stage("apply.places");
        // Most edits leave every point where it was in the list, so each
        // is asked of its own place first, and only a list that shifted
        // is looked up by the points themselves (ryueda 25.A).
        let shifted =
            old_points.len() != new.points.len() || old_points.iter().ne(new.points.iter());
        let old_at: HashMap<&NetPoint<Key>, usize> = if shifted {
            old_points.iter().enumerate().map(|(i, p)| (p, i)).collect()
        } else {
            HashMap::new()
        };
        let copper = &self.copper;
        let kept = std::mem::take(&mut self.landed);
        let again = |p: &NetPoint<Key>| marks.iter().any(|r| r.contains(p.at));
        let placed_of = |l: Landing<Key>| {
            let at = copper.placement_of(&l);
            (l, at)
        };
        (self.landed, self.placed) = if shifted {
            new.points
                .par_iter()
                .map(|p| {
                    let was = old_at
                        .get(p)
                        .filter(|_| !again(p))
                        .map(|&i| kept[i].clone());
                    placed_of(was.unwrap_or_else(|| copper.land(p.at, p.side)))
                })
                .unzip()
        } else {
            new.points
                .par_iter()
                .zip(kept)
                .map(|(p, was)| {
                    placed_of(if again(p) {
                        copper.land(p.at, p.side)
                    } else {
                        was
                    })
                })
                .unzip()
        };
        drop(stage);
        // The items whose net alone changed, marked for what judges places
        // (ryueda 16.D's regional rules: a re-netted via may leave a track
        // end open), though their copper didn't move.
        let mut marks = marks;
        marks.extend(
            claimed
                .iter()
                .filter_map(|k| new.items.get(k).and_then(|it| it.shape.bounds())),
        );
        let stage = crate::profile::stage("apply.view");
        let redone = if claimed.is_empty() {
            self.view.apply(&self.copper, &changed)
        } else {
            let mut redo = changed.clone();
            redo.extend(claimed);
            self.view.apply(&self.copper, &redo)
        };
        self.measured.forget(&redone);
        drop(stage);
        let _stage = crate::profile::stage("apply.compare");
        self.report =
            self.compare
                .apply(&self.view, &self.copper, &new.points, &self.placed, &redone);
        Some(Changed {
            keys,
            refs,
            marks,
            resolved: changed,
        })
    }

    /// Every piece of an island with its body.
    fn island_bodies(&self, id: &IslandId<Key>) -> Vec<((Key, u32), Body)> {
        let Some(island) = self.copper.island(&Node::Piece(id.0.clone(), id.1)) else {
            return Vec::new();
        };
        let mut by_item: BTreeMap<&Key, Vec<(u32, Body)>> = BTreeMap::new();
        let mut out = Vec::new();
        for (k, i) in &island.pieces {
            let bodies = by_item
                .entry(k)
                .or_insert_with(|| self.copper.piece_bodies(k));
            if let Some((_, b)) = bodies.iter().find(|(j, _)| j == i) {
                out.push(((k.clone(), *i), b.clone()));
            }
        }
        out
    }

    /// The layer a piece lies on.
    pub fn layer_of(&self, k: &Key) -> usize {
        self.copper.item(k).map_or(0, |it| it.layer)
    }
}

/// The nearest pair of pieces between two islands, and their distance.
type Nearest = (Distance, (Key, u32), (Key, u32));

/// A link between two islands, by their indices (the lesser first).
type Link = ((usize, usize), Arc<Nearest>);

/// A pair of a tree's islands and what it measured (`None`: nothing).
type Kept = ((usize, usize), Option<Arc<Nearest>>);

/// An island's bodies, as the nearest pairs read them.
type Bodies = Arc<Vec<((Key, u32), Body)>>;

/// What one check's spanning trees have measured: each island's bodies
/// and each pair of islands' nearest pieces, shared between the trees.
/// Copper reaching none of its pads (#1388) grows a tree over itself and
/// every island its net's pads lie on, which are the net's own open's
/// islands; measured afresh, each such island cost a whole tree again
/// (#1451: limesdr-usb's GND without its pours, 486 islands, three minutes
/// a tree). A pair is kept by its two islands in the order a tree
/// measures them (the lesser index first), so a shared measure is the one
/// a fresh tree would take. Islands are numbered as they are first asked
/// for, so a tree's rounds look pairs up by number, one lock a round.
///
/// Kept on [`Connectivity`] across edits (ryueda 21.C, #1127): an edit
/// forgets the islands it changed ([`Measured::forget`]), and every other
/// island's bodies and pairs are its very bodies and pairs again.
#[derive(Default)]
pub struct Measured {
    store: Mutex<Store>,
    measured: AtomicUsize,
}

impl Clone for Measured {
    fn clone(&self) -> Measured {
        Measured {
            store: Mutex::new(self.store.lock().unwrap().clone()),
            measured: AtomicUsize::new(self.measured.load(Ordering::Relaxed)),
        }
    }
}

#[derive(Clone, Default)]
struct Store {
    slots: HashMap<IslandId<Key>, usize>,
    bodies: Vec<Bodies>,
    boxes: Vec<Option<Rect>>,
    pairs: HashMap<(usize, usize), Option<Arc<Nearest>>>,
}

impl Measured {
    /// Forgets islands an edit redid ([`IslandView::apply`]'s): their
    /// slots and every pair holding one. Their bodies stay unreachable
    /// until the store is cleared, when it holds four times the slots it
    /// uses.
    pub fn forget(&self, ids: &BTreeSet<IslandId<Key>>) {
        let mut s = self.store.lock().unwrap();
        let gone: std::collections::HashSet<usize> =
            ids.iter().filter_map(|id| s.slots.remove(id)).collect();
        if !gone.is_empty() {
            s.pairs
                .retain(|(a, b), _| !gone.contains(a) && !gone.contains(b));
        }
        if s.bodies.len() > 1024 && s.bodies.len() > 4 * s.slots.len() {
            *s = Store::default();
        }
    }

    /// How many pairs of islands were measured, not taken from before.
    pub fn pairs_measured(&self) -> usize {
        self.measured.load(Ordering::Relaxed)
    }

    /// How many islands' bodies are kept.
    pub fn islands_kept(&self) -> usize {
        self.store.lock().unwrap().bodies.len()
    }

    /// Each island's number, bodies and box, its bodies built (outside
    /// the lock) the first time it is asked for.
    fn islands(&self, c: &Connectivity, ids: &[&IslandId<Key>]) -> Islands {
        let missing: Vec<&IslandId<Key>> = {
            let s = self.store.lock().unwrap();
            ids.iter()
                .copied()
                .filter(|id| !s.slots.contains_key(*id))
                .collect()
        };
        let built: Vec<Bodies> = missing
            .par_iter()
            .map(|id| Arc::new(c.island_bodies(id)))
            .collect();
        let mut s = self.store.lock().unwrap();
        for (id, b) in missing.into_iter().zip(built) {
            if !s.slots.contains_key(id) {
                let slot = s.bodies.len();
                s.boxes.push(island_box(&b));
                s.bodies.push(b);
                s.slots.insert(id.clone(), slot);
            }
        }
        let slots: Vec<usize> = ids.iter().map(|id| s.slots[*id]).collect();
        Islands {
            bodies: slots.iter().map(|&k| s.bodies[k].clone()).collect(),
            boxes: slots.iter().map(|&k| s.boxes[k]).collect(),
            slots,
        }
    }
}

/// A tree's islands: their numbers in [`Measured`], bodies and boxes.
struct Islands {
    slots: Vec<usize>,
    bodies: Vec<Bodies>,
    boxes: Vec<Option<Rect>>,
}

/// The box of every solid of an island's bodies; `None` with none.
fn island_box(bodies: &[((Key, u32), Body)]) -> Option<Rect> {
    let mut boxes = bodies
        .iter()
        .filter(|(_, b)| !b.is_empty())
        .flat_map(|(_, b)| b.boxes.iter());
    let first = *boxes.next()?;
    Some(boxes.fold(first, |r, b| Rect {
        min: Point::new(r.min.x.min(b.min.x), r.min.y.min(b.min.y)),
        max: Point::new(r.max.x.max(b.max.x), r.max.y.max(b.max.y)),
    }))
}

/// A lower bound on the distance two islands' nearest pair measures:
/// their boxes' gap, rounded down and less a nanometre (the measure
/// rounds to the nearest). 0 for an island with no box, which measures
/// nothing.
fn lower_bound(a: Option<Rect>, b: Option<Rect>) -> i64 {
    let (Some(a), Some(b)) = (a, b) else {
        return 0;
    };
    let gap = |lo: i64, hi: i64| u128::from(lo.saturating_sub(hi).max(0).unsigned_abs());
    let dx = gap(b.min.x, a.max.x).max(gap(a.min.x, b.max.x));
    let dy = gap(b.min.y, a.max.y).max(gap(a.min.y, b.max.y));
    let d = (dx * dx + dy * dy).isqrt();
    i64::try_from(d)
        .unwrap_or(i64::MAX)
        .saturating_sub(1)
        .max(0)
}

/// The connections that would close an open net: a spanning tree over
/// its islands (Prim's, from the least island), each edge the nearest
/// pair of pieces between an island in the tree and one not yet in it,
/// ties to the lesser pieces. Exact distances; deterministic.
pub fn connections(c: &Connectivity, open: &Open<Key>) -> Vec<Connection> {
    connections_in(c, open, &Measured::default())
}

/// [`connections`], taking what `m` has measured and keeping what it
/// measures.
pub fn connections_in(c: &Connectivity, open: &Open<Key>, m: &Measured) -> Vec<Connection> {
    let ids: Vec<&IslandId<Key>> = open.islands.iter().map(|(id, _)| id).collect();
    let n = ids.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let isl = m.islands(c, &ids);
    // Prim's, growing from island 0: each island outside keeps its best
    // link to the tree, by (distance, the lesser island's piece, the
    // other's, the pair) as the pair is oriented lesser island first
    // (ryueda 7.E: the whole table of pairs first was quadratic in
    // islands). A link is measured only when it could be the least: each
    // island joined gives the rest a lower bound, its boxes' gap, and a
    // round measures the bounds no greater than the least link measured
    // until none is left (#1451: limesdr-usb's GND without its pours has
    // 486 islands, most far apart). The tree is the one measuring every
    // link gives, ties included: a bound equal to a measured distance is
    // measured.
    let mut inside = vec![false; n];
    let mut best: Vec<Option<Link>> = vec![None; n];
    let mut bounds: Vec<BinaryHeap<Reverse<(i64, usize)>>> = vec![BinaryHeap::new(); n];
    let mut joined = 0usize;
    inside[0] = true;
    for _ in 1..n {
        for j in (0..n).filter(|&j| !inside[j]) {
            let lb = lower_bound(isl.boxes[joined], isl.boxes[j]);
            bounds[j].push(Reverse((lb, joined)));
        }
        loop {
            let least = (0..n)
                .filter(|&j| !inside[j])
                .filter_map(|j| best[j].as_ref().map(|b| b.1.0.nm))
                .min();
            // Without a link measured yet, the least bound's.
            let limit = least.or_else(|| {
                (0..n)
                    .filter(|&j| !inside[j])
                    .filter_map(|j| bounds[j].peek().map(|r| r.0.0))
                    .min()
            });
            let Some(limit) = limit else {
                break;
            };
            let mut due: Vec<(usize, usize)> = Vec::new();
            for j in (0..n).filter(|&j| !inside[j]) {
                while let Some(&Reverse((lb, t))) = bounds[j].peek() {
                    if lb > limit {
                        break;
                    }
                    bounds[j].pop();
                    due.push((t, j));
                }
            }
            if due.is_empty() {
                break;
            }
            for (j, at, f) in m.links(&isl, &due) {
                let better = best[j]
                    .as_ref()
                    .is_none_or(|(b_at, b)| (f.0.nm, &f.1, &f.2, at) < (b.0.nm, &b.1, &b.2, *b_at));
                if better {
                    best[j] = Some((at, f));
                }
            }
        }
        let pick = (0..n)
            .filter(|&j| !inside[j])
            .filter_map(|j| best[j].as_ref().map(|b| (j, b)))
            .min_by(|(_, (x_at, x)), (_, (y_at, y))| {
                (x.0.nm, &x.1, &x.2, x_at).cmp(&(y.0.nm, &y.1, &y.2, y_at))
            });
        let Some((j, (lo, _), f)) = pick.map(|(j, (at, f))| (j, *at, f.clone())) else {
            break;
        };
        let (d, a, b) = (*f).clone();
        // The tree's end first, the points with their pieces (#2146).
        let (a, b, distance) = if inside[lo] {
            (a, b, d)
        } else {
            (b, a, d.turned())
        };
        out.push(Connection { a, b, distance });
        inside[j] = true;
        joined = j;
    }
    out
}

impl Measured {
    /// The links between each pair `(t, j)` of a tree's islands, as `(j,
    /// the pair lesser first, its nearest pieces)`: those kept taken under
    /// one lock, the rest measured in parallel outside it and kept.
    fn links(
        &self,
        isl: &Islands,
        pairs: &[(usize, usize)],
    ) -> Vec<(usize, (usize, usize), Arc<Nearest>)> {
        let ends = |(t, j): (usize, usize)| (t.min(j), t.max(j));
        let key = |p: (usize, usize)| {
            let (lo, hi) = ends(p);
            (isl.slots[lo], isl.slots[hi])
        };
        let (mut found, missing) = {
            let s = self.store.lock().unwrap();
            let mut found: Vec<Kept> = Vec::new();
            let mut missing: Vec<(usize, usize)> = Vec::new();
            for &p in pairs {
                match s.pairs.get(&key(p)) {
                    Some(f) => found.push((p, f.clone())),
                    None => missing.push(p),
                }
            }
            (found, missing)
        };
        if !missing.is_empty() {
            let fresh: Vec<Kept> = missing
                .par_iter()
                .map(|&p| {
                    let (lo, hi) = ends(p);
                    let f = ryu_copper::index::nearest_pair(&isl.bodies[lo], &isl.bodies[hi]);
                    (p, f.map(Arc::new))
                })
                .collect();
            self.measured.fetch_add(fresh.len(), Ordering::Relaxed);
            let mut s = self.store.lock().unwrap();
            for (p, f) in &fresh {
                s.pairs.entry(key(*p)).or_insert_with(|| f.clone());
            }
            found.extend(fresh);
        }
        found
            .into_iter()
            .filter_map(|(p, f)| Some((p.1, ends(p), f?)))
            .collect()
    }
}

/// A connection as answers print it: each end's reference, layer and
/// point, and the distance.
pub fn connection_json(c: &Connectivity, x: &Connection) -> serde_json::Value {
    serde_json::json!({
        "a": c.built.reference(&x.a.0),
        "a_layer": c.built.layer_name(c.layer_of(&x.a.0)),
        "a_at": [x.distance.a.x, x.distance.a.y],
        "b": c.built.reference(&x.b.0),
        "b_layer": c.built.layer_name(c.layer_of(&x.b.0)),
        "b_at": [x.distance.b.x, x.distance.b.y],
        "distance_nm": x.distance.nm,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ryueda 25.A: on a board whose vias leave unused copper out, the
    /// delta's layout, report and islands equal a connectivity built from
    /// the edited shapes, for edits that flash a via's inner copper on and
    /// off and move a track off it.
    #[test]
    fn a_delta_on_a_flashing_board_equals_apply() {
        use super::super::file::CopperLayer;
        use super::super::shapes::{
            self, Spans,
            tests::{a_net, placed, placed_on},
        };
        let (_d0, p0, id) = placed();
        let net = a_net(&p0);
        let via = |vid: &str, x: i64| {
            (
                format!("boards/b/vias/{vid}.json"),
                format!(
                    r#"{{"at":[{x},1000000],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","net":"{net}","unused":"remove_keep_ends"}}"#
                ),
            )
        };
        let track = |x0: i64| {
            (
                "boards/b/tracks/t1.json".to_owned(),
                format!(
                    r#"{{"format":2,"kind":"ryueda.track","layer":"in1","net":"{net}","points":[[{x0},1000000],[{},1000000]],"width_nm":200000}}"#,
                    x0 + 2_000_000
                ),
            )
        };
        let mut pour = super::super::pour::Pour::whole(&net, CopperLayer::Inner(2));
        pour.clearance_nm = Some(200_000);
        let base: Vec<(String, String)> = vec![
            via("v1", 4_000_000),
            via("v2", 12_000_000),
            (
                "boards/b/pours/p1.json".into(),
                crate::doc::to_string(&pour, super::super::file::POUR_KIND, 1),
            ),
        ];
        let with = |add: Vec<(String, String)>| -> Vec<(String, String)> {
            base.iter().cloned().chain(add).collect()
        };
        let steps = vec![
            ("a track on in1 meeting v1", with(vec![track(4_000_000)])),
            ("the track moved off v1", with(vec![track(6_000_000)])),
            ("the track back on v1", with(vec![track(4_000_000)])),
            ("the track gone", with(vec![])),
        ];
        let (_d, p, _) = placed_on(4, &base);
        let b = &p.boards[&id];
        let mut was = shapes::pieces(&p, b, None).unwrap();
        let mut old = shapes::assemble(&p, b, &was, &[]).unwrap();
        let mut conn = connect("b", &old);
        let mut keep = Vec::new();
        for (what, files) in steps {
            let (d2, p2, _) = placed_on(4, &files);
            let b2 = &p2.boards[&id];
            let now = shapes::pieces(&p2, b2, Some(&was)).unwrap();
            let old_flashed = FlashedCopper::of(&old);
            let (s, _, _, reflashed) = shapes::assemble_edit_with(
                &p2,
                b2,
                &was,
                &now,
                old.clone(),
                &Spans::of(&was),
                None,
            )
            .unwrap();
            let delta = Delta {
                was: &was,
                now: &now,
                old_pours: &old.pours,
                old_flashed: old_flashed.as_ref(),
                reflashed: &reflashed,
            };
            conn.apply_delta("b", &s, Some(&delta)).expect(what);
            let fresh = connect("b", &s);
            assert_eq!(conn.built.layout.items, fresh.built.layout.items, "{what}");
            assert_eq!(conn.built.layout.holes, fresh.built.layout.holes, "{what}");
            assert_eq!(conn.report, fresh.report, "{what}");
            assert_eq!(
                format!("{:?}", conn.copper.islands()),
                format!("{:?}", fresh.copper.islands()),
                "{what}"
            );
            was = now;
            old = s;
            keep.push((d2, p2));
        }
    }

    /// 7.D's connections: every pair of islands measured first.
    fn connections_all_pairs(c: &Connectivity, open: &Open<Key>) -> Vec<Connection> {
        let islands: Vec<Vec<((Key, u32), Body)>> = open
            .islands
            .iter()
            .map(|(id, _)| c.island_bodies(id))
            .collect();
        let n = islands.len();
        let mut near: BTreeMap<(usize, usize), Nearest> = BTreeMap::new();
        for i in 0..n {
            for j in i + 1..n {
                if let Some(found) = ryu_copper::index::nearest_pair(&islands[i], &islands[j]) {
                    near.insert((i, j), found);
                }
            }
        }
        let mut inside = vec![false; n];
        let mut out = Vec::new();
        if n == 0 {
            return out;
        }
        inside[0] = true;
        for _ in 1..n {
            let best = near
                .iter()
                .filter(|((i, j), _)| inside[*i] != inside[*j])
                .min_by(|(_, x), (_, y)| (x.0.nm, &x.1, &x.2).cmp(&(y.0.nm, &y.1, &y.2)));
            let Some(((i, j), (d, a, b))) = best else {
                break;
            };
            let (i, j) = (*i, *j);
            let (a, b, distance) = if inside[i] {
                (a.clone(), b.clone(), *d)
            } else {
                (b.clone(), a.clone(), d.turned())
            };
            out.push(Connection { a, b, distance });
            inside[i] = true;
            inside[j] = true;
        }
        out
    }
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    /// Net a on two pads 8 mm apart, net b on one pad between them, above.
    fn two_and_one() -> BoardShapes {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd(
                "r2",
                "1",
                (10 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .smd("r3", "1", (6 * MM, 8 * MM), (600 * UM, 600 * UM), Some("b"));
        s
    }

    /// The connections grown one island at a time (ryueda 7.E) are those
    /// the table of every pair gave, on seeded scatters of one net's pads.
    #[test]
    fn connections_are_the_all_pairs_ones() {
        let mut g = 0x7261_7473u64;
        let mut next = || {
            g = g
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (g >> 33) as i64
        };
        for case in 0..12 {
            let mut s = board(40 * MM, 30 * MM);
            for i in 0..(3 + case % 10) {
                let (x, y) = (MM + next() % (38 * MM), MM + next() % (28 * MM));
                s.smd(
                    &format!("r{i}"),
                    "1",
                    (x, y),
                    (600 * UM, 600 * UM),
                    Some("a"),
                );
            }
            let c = connect("b", &s);
            for o in &c.report.opens {
                assert_eq!(
                    connections(&c, o),
                    connections_all_pairs(&c, o),
                    "case {case}"
                );
            }
        }
    }

    /// #2146: each end's point lies on the piece it is given for, whichever
    /// of the pair's islands the tree reached first.
    #[test]
    fn a_connections_points_lie_on_their_own_pieces() {
        let mut next = seeded(0x2146);
        let mut turned = 0;
        for case in 0..12 {
            let mut s = board(40 * MM, 30 * MM);
            for i in 0..(3 + case % 10) {
                let at = (MM + next(38 * MM), MM + next(28 * MM));
                s.smd(&format!("r{i}"), "1", at, (600 * UM, 600 * UM), Some("a"));
            }
            let c = connect("b", &s);
            for o in &c.report.opens {
                let order: Vec<&IslandId<Key>> = o.islands.iter().map(|(id, _)| id).collect();
                for x in connections(&c, o) {
                    let island = |k: &Key| {
                        order
                            .iter()
                            .position(|id| c.island_bodies(id).iter().any(|((own, _), _)| own == k))
                    };
                    turned += usize::from(island(&x.a.0) > island(&x.b.0));
                    for (end, at) in [(&x.a, x.distance.a), (&x.b, x.distance.b)] {
                        let bodies: Vec<Body> = order
                            .iter()
                            .flat_map(|id| c.island_bodies(id))
                            .filter(|(own, _)| own == end)
                            .map(|(_, b)| b)
                            .collect();
                        assert!(
                            bodies.iter().flat_map(|b| b.boxes.iter()).any(|r| {
                                // Within the nanometre a point is rounded by.
                                r.min.x - 1 <= at.x
                                    && at.x <= r.max.x + 1
                                    && r.min.y - 1 <= at.y
                                    && at.y <= r.max.y + 1
                            }),
                            "case {case}: {at:?} isn't on {end:?}"
                        );
                    }
                }
            }
        }
        assert!(
            turned > 0,
            "no connection grown from the pair's later island"
        );
    }

    /// #1451: copper reaching none of its pads grows a tree over itself
    /// and its net's pad islands, as `drc::padless` does. With the trees
    /// sharing one `Measured`, no pair is measured twice, and links far
    /// from the tree aren't measured at all, and every tree is the one
    /// measuring every pair gives.
    #[test]
    fn dangling_copper_measures_its_nets_pad_islands_once() {
        let (h, d) = (12i64, 9i64);
        let mut s = board(60 * MM, 30 * MM);
        for i in 0..h {
            let (x, y) = (3 * MM + i * 4 * MM, 5 * MM + (i % 3) * 7 * MM);
            s.smd(
                &format!("r{i}"),
                "1",
                (x, y),
                (600 * UM, 600 * UM),
                Some("a"),
            );
        }
        for i in 0..d {
            let (x, y) = (5 * MM + i * 6 * MM, 25 * MM);
            s.via(&format!("v{i}"), "a", (x, y), 300 * UM, 600 * UM);
        }
        let c = connect("b", &s);
        let [open] = c.report.opens.as_slice() else {
            panic!("one open: {:?}", c.report.opens);
        };
        assert_eq!(open.islands.len(), h as usize);
        let dangling: Vec<IslandId<Key>> = c
            .copper
            .islands()
            .into_iter()
            .filter(|i| i.items.iter().all(|k| matches!(k, Key::Via(..))))
            .map(|i| i.id)
            .collect();
        assert_eq!(dangling.len(), d as usize);
        let m = Measured::default();
        assert_eq!(
            connections_in(&c, open, &m),
            connections_all_pairs(&c, open)
        );
        for id in &dangling {
            let mut on = vec![(id.clone(), Vec::new())];
            on.extend(open.islands.iter().cloned());
            let tree = Open {
                net: "a".to_owned(),
                islands: on,
            };
            assert_eq!(
                connections_in(&c, &tree, &m),
                connections_all_pairs(&c, &tree)
            );
        }
        let (h, d) = (h as usize, d as usize);
        assert_eq!(m.islands_kept(), h + d);
        // Each island measured against its few nearest: the whole table
        // would be h(h-1)/2 + d*h, a fresh tree per dangling island
        // d*h(h+1)/2 more (#1451).
        assert!(m.pairs_measured() <= 2 * (h + d), "{}", m.pairs_measured());
    }

    /// A seeded generator for the tests below.
    fn seeded(seed: u64) -> impl FnMut(i64) -> i64 {
        let mut g = seed;
        move |n| {
            g = g
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((g >> 33) as i64).rem_euclid(n)
        }
    }

    /// #1451: the lazy Prim's bound never passes what the nearest pair
    /// measures, on islands whose boxes' gap is below their distance
    /// (round pads and vias, slanted tracks, arcs); and it is exactly a
    /// nanometre under it for squares facing along an axis, so a bound
    /// any larger shows.
    #[test]
    fn the_lower_bound_never_passes_the_measure() {
        let mut strict = 0usize;
        for case in 0..16u64 {
            let mut r = seeded(0x6c62_6f75 + case);
            let mut s = board(40 * MM, 30 * MM);
            for i in 0..6 {
                let at = |r: &mut dyn FnMut(i64) -> i64| (MM + r(38 * MM), MM + r(28 * MM));
                let (a, b, m) = (at(&mut r), at(&mut r), at(&mut r));
                let net = format!("n{i}");
                match i % 4 {
                    0 => s.round(&format!("r{i}"), "1", a, 300 * UM + r(MM), Some(&net)),
                    1 => s.via(&format!("v{i}"), &net, a, 300 * UM, 600 * UM),
                    2 => s.track(&format!("t{i}"), &net, CopperLayer::Top, 150 * UM, &[a, b]),
                    _ if a != m
                        && m != b
                        && (m.0 - a.0) * (b.1 - a.1) != (m.1 - a.1) * (b.0 - a.0) =>
                    {
                        s.arc_track(
                            &format!("t{i}"),
                            &net,
                            CopperLayer::Top,
                            150 * UM,
                            [a, m, b],
                        )
                    }
                    _ => s.track(&format!("t{i}"), &net, CopperLayer::Top, 150 * UM, &[a, m]),
                };
            }
            let c = connect("b", &s);
            let islands: Vec<_> = c.copper.islands().into_iter().map(|i| i.id).collect();
            for (n, a) in islands.iter().enumerate() {
                for b in &islands[n + 1..] {
                    let (ba, bb) = (c.island_bodies(a), c.island_bodies(b));
                    let Some(d) = ryu_copper::index::nearest_pair(&ba, &bb) else {
                        continue;
                    };
                    let lb = lower_bound(island_box(&ba), island_box(&bb));
                    assert!(lb <= d.0.nm, "case {case}: bound {lb} past {}", d.0.nm);
                    strict += usize::from(lb + 1 < d.0.nm);
                }
            }
        }
        assert!(strict > 0, "no pair whose boxes' gap is below its distance");
        // Squares facing along x, 1.5 mm apart: the gap is the distance.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a")).smd(
            "r2",
            "1",
            (7_500 * UM, 5 * MM),
            (MM, MM),
            Some("b"),
        );
        let c = connect("b", &s);
        let islands: Vec<_> = c.copper.islands().into_iter().map(|i| i.id).collect();
        let (ba, bb) = (c.island_bodies(&islands[0]), c.island_bodies(&islands[1]));
        let d = ryu_copper::index::nearest_pair(&ba, &bb).unwrap();
        assert_eq!(d.0.nm, 1_500 * UM);
        assert_eq!(lower_bound(island_box(&ba), island_box(&bb)), d.0.nm - 1);
    }

    /// #1451: round pads on a grid, one net, its links tied by the dozen
    /// (equal spacings), named in a seeded order so the tie goes by piece
    /// to a link whose bound comes later: the lazy tree is the one the
    /// table of every pair gives.
    #[test]
    fn tied_links_are_the_all_pairs_ones() {
        for case in 0..12u64 {
            let mut r = seeded(0x7469_6573 + case);
            let (cols, rows, step) = (6i64, 4i64, 3 * MM);
            let mut s = board(cols * step + 2 * MM, rows * step + 2 * MM);
            let mut names: Vec<i64> = (0..cols * rows).collect();
            for i in (1..names.len()).rev() {
                names.swap(i, r(i as i64 + 1) as usize);
            }
            for (k, name) in names.iter().enumerate() {
                if r(4) == 0 {
                    continue;
                }
                let (x, y) = (k as i64 % cols, k as i64 / cols);
                s.round(
                    &format!("r{name}"),
                    "1",
                    (MM + x * step, MM + y * step),
                    600 * UM,
                    Some("a"),
                );
            }
            let c = connect("b", &s);
            for o in &c.report.opens {
                assert_eq!(
                    connections(&c, o),
                    connections_all_pairs(&c, o),
                    "case {case}"
                );
            }
        }
    }

    #[test]
    fn pads_jumpered_inside_a_part_need_no_copper_between_them() {
        // One part's two pads on net a, apart, jumpered inside the part
        // (ryueda 22.C): no open.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd(
                "u1",
                "2",
                (10 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            );
        assert_eq!(connect("b", &s).report.opens.len(), 1);
        for p in &mut s.pads {
            p.joined = Some("u1#0".into());
        }
        let c = connect("b", &s);
        assert!(c.report.opens.is_empty(), "{:?}", c.report.opens);
        assert!(c.report.shorts.is_empty());
    }

    #[test]
    fn an_unrouted_net_is_open_with_its_next_connection() {
        let c = connect("b", &two_and_one());
        assert!(c.report.judged);
        assert_eq!(c.report.opens.len(), 1);
        assert_eq!(c.report.opens[0].net, "a");
        assert!(c.report.shorts.is_empty());
        let next = connections(&c, &c.report.opens[0]);
        assert_eq!(next.len(), 1);
        // Pad edges 8 mm - 600 µm apart.
        assert_eq!(next[0].distance.nm, 8 * MM - 600 * UM);
        assert_eq!(c.built.reference(&next[0].a.0), "b:r1/1");
        assert_eq!(c.built.reference(&next[0].b.0), "b:r2/1");
    }

    #[test]
    fn a_track_closes_the_net_and_one_through_another_pad_shorts() {
        let mut s = two_and_one();
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        );
        let c = connect("b", &s);
        assert!(c.report.opens.is_empty(), "{:?}", c.report.opens);
        assert!(c.report.shorts.is_empty());
        s.track(
            "t2",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(6 * MM, 5 * MM), (6 * MM, 8 * MM)],
        );
        let c = connect("b", &s);
        assert_eq!(c.report.shorts.len(), 1);
        let nets: Vec<&str> = c.report.shorts[0]
            .nets
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(nets, ["a", "b"]);
        assert!(
            c.report.shorts[0].contacts.iter().any(|(x, y)| {
                let r = [c.built.reference(x), c.built.reference(y)];
                r.contains(&"b:track/t2".to_owned()) && r.contains(&"b:r3/1".to_owned())
            }),
            "{:?}",
            c.report.shorts[0].contacts
        );
    }

    #[test]
    fn a_via_joins_the_layers() {
        let mut s = two_and_one();
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (4 * MM, 5 * MM)],
        )
        .via("v1", "a", (4 * MM, 5 * MM), 300 * UM, 600 * UM)
        .track(
            "t2",
            "a",
            CopperLayer::Bottom,
            250 * UM,
            &[(4 * MM, 5 * MM), (8 * MM, 5 * MM)],
        )
        .via("v2", "a", (8 * MM, 5 * MM), 300 * UM, 600 * UM)
        .track(
            "t3",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(8 * MM, 5 * MM), (10 * MM, 5 * MM)],
        );
        let c = connect("b", &s);
        assert!(c.report.opens.is_empty(), "{:?}", c.report.opens);
        assert!(c.report.mismatches.is_empty());
        // The same on one thread and eight.
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| {
                    let c = connect("b", &s);
                    format!("{:?}{:?}", c.report, c.copper.islands())
                })
        };
        assert_eq!(run(1), run(8));
    }

    /// A via added to its tracks and taken away again resolves nothing
    /// (ryueda 21.D, #1277): its drill goes in after its pads and out
    /// before them. Drill first, the tracks ending inside it (narrower
    /// than the drill, so none holds it) resolved and then went back to
    /// plain; on the RP2040's planes that was 100 to 490 ms a route.
    #[test]
    fn a_via_added_and_taken_away_resolves_nothing() {
        let board = |with_via: bool| {
            let mut s = two_and_one();
            s.track(
                "t1",
                "a",
                CopperLayer::Top,
                250 * UM,
                &[(2 * MM, 5 * MM), (4 * MM, 5 * MM)],
            )
            .track(
                "t2",
                "a",
                CopperLayer::Bottom,
                250 * UM,
                &[(4 * MM, 5 * MM), (8 * MM, 5 * MM)],
            );
            if with_via {
                s.via("v1", "a", (4 * MM, 5 * MM), 300 * UM, 600 * UM);
            }
            s
        };
        let (without, with) = (board(false), board(true));
        let mut c = connect("b", &without);
        let before = c.copper.resolves();
        c.apply("b", &with).expect("the same layers");
        assert_eq!(
            c.copper.resolves() - before,
            0,
            "the via put in resolved its tracks"
        );
        assert_eq!(
            format!("{:?}", c.report),
            format!("{:?}", connect("b", &with).report)
        );
        c.apply("b", &without).expect("the same layers");
        assert_eq!(
            c.copper.resolves() - before,
            0,
            "the via taken out resolved its tracks"
        );
        assert_eq!(
            format!("{:?}", c.report),
            format!("{:?}", connect("b", &without).report)
        );
    }

    #[test]
    fn a_track_claiming_the_wrong_net_is_a_mismatch() {
        let mut s = two_and_one();
        s.track(
            "t1",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        );
        let c = connect("b", &s);
        assert_eq!(c.report.mismatches.len(), 1);
        assert_eq!(c.report.mismatches[0].net, "a");
    }
}
