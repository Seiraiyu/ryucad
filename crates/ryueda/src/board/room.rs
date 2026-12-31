//! Rooms (ryueda 16.E, design 1360's placement): an area of the board,
//! the sides it holds, the parts that belong in it, and whether anything
//! else may enter. A room is also a rule scope, `{"region": ID}`.

use super::drc::Dirty;
use super::file::{Contour, CopperLayer, PlacementSide};
use super::layout::Key;
use super::shapes::{BoardShapes, Obj, RoomInfo};
use crate::fault::Fault;
use crate::query::Query;
use ryu_board::geom::{Pen, Rect, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use ryu_copper::poly::Polygons;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub const ROOM_KIND: &str = "ryueda.room";
pub const ROOM_FORMAT: u64 = 1;

/// `boards/<id>/rooms/<room>.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Room {
    pub contour: Contour,
    /// The sides the room holds; empty is both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sides: Vec<PlacementSide>,
    /// The parts that belong in it (a query over parts).
    pub parts: Query,
    /// Nothing else may enter.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strict: bool,
}

impl Room {
    /// Whether it holds a part on `side`.
    pub fn holds(&self, side: PlacementSide) -> bool {
        self.sides.is_empty() || self.sides.contains(&side)
    }
}

/// A room's own faults: its contour's (as a keepout's), a side listed
/// twice, and a `parts` query using anything but part terms.
pub fn judge(r: &Room) -> Vec<Fault> {
    let mut out: Vec<Fault> = super::keepout::contour_fault(&r.contour, "a room's contour")
        .into_iter()
        .collect();
    if r.sides.len() == 2 && r.sides[0] == r.sides[1] {
        out.push(
            Fault::error(
                crate::error::Code::InvalidDocument,
                "a room lists each side once",
            )
            .with("pointer", "/sides"),
        );
    }
    out.extend(super::rules::part_query_fault(&r.parts, "/parts"));
    out
}

/// The rooms one item lies in (ryueda 16.E), by ID: wholly inside, and
/// touching (which holds the inside ones too).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rooms {
    pub inside: Vec<String>,
    pub touching: Vec<String>,
}

/// The rooms each item of a board lies in, by the item's reference: a
/// part by its owner (`<board>:<label>`), a pad, track or via by its own
/// (`<board>:track/<id>`), and a pour by its (`<board>:pour/<id>`), every
/// piece of its fill together. Built once a check; empty where no room
/// holds or touches anything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Membership {
    /// Whether it was worked out: an item it doesn't name is then in no
    /// room, not in rooms nobody knows (ryueda 27.A), so a rule scoped by
    /// `not` a room judges it even where no room holds anything.
    pub known: bool,
    pub by: BTreeMap<String, Rooms>,
}

impl Membership {
    pub fn is_empty(&self) -> bool {
        self.by.is_empty()
    }

    /// The references whose rooms aren't `now`'s (ryueda 27.A).
    pub(crate) fn changed(&self, now: &Membership) -> Vec<String> {
        let one = |a: &Membership, b: &Membership| -> Vec<String> {
            (a.by.iter().filter(|(k, v)| b.by.get(*k) != Some(*v)))
                .map(|(k, _)| k.clone())
                .collect()
        };
        if self == now {
            return Vec::new();
        }
        let mut out = one(self, now);
        out.extend(one(now, self));
        out
    }
}

/// A room's area as bodies: what it covers and its edge.
pub(crate) struct Area {
    body: Body,
    edge: Body,
    bounds: Option<Rect>,
}

impl Area {
    pub(crate) fn of(shape: &Shape, opts: &BodyOptions) -> Area {
        let mut edge = Shape::default();
        for part in &shape.parts {
            if let Piece::Region(r) = &part.piece {
                for c in std::iter::once(&r.outer).chain(&r.holes) {
                    edge.parts.push(Part {
                        polarity: Polarity::Positive,
                        piece: Piece::Stroke(Stroke {
                            path: c.edges().to_vec(),
                            pen: Pen::Round(0),
                        }),
                    });
                }
            }
        }
        Area {
            body: Body::of_shape(shape, opts),
            edge: Body::of_shape(&edge, opts),
            bounds: shape.bounds(),
        }
    }

    /// Whether `b` lies wholly inside, clear of the edge: an uncertain
    /// verdict is not inside.
    pub(crate) fn holds(&self, b: &Body) -> bool {
        !b.solids.is_empty()
            && b.solids
                .iter()
                .all(|x| measure::contains(&self.body, x.probe()).is_yes())
            && measure::touches(b, &self.edge) == Verdict::No
    }

    /// Whether `b` touches it at all: an uncertain verdict touches.
    pub(crate) fn touches(&self, b: &Body) -> bool {
        measure::touches(&self.body, b) != Verdict::No
    }

    /// Whether a shape's box meets the room's: when not, it is neither
    /// in nor touching it.
    pub(crate) fn near(&self, shape: &Shape) -> bool {
        match (self.bounds, shape.bounds()) {
            (Some(a), Some(b)) => {
                a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
            }
            _ => false,
        }
    }
}

/// Whether a room holds an item on these sides (top, bottom).
fn holds_sides(r: &RoomInfo, sides: [bool; 2]) -> bool {
    r.sides.is_empty()
        || (sides[0] && r.sides.contains(&PlacementSide::Top))
        || (sides[1] && r.sides.contains(&PlacementSide::Bottom))
}

/// Each item's rooms (ryueda 16.E): a part's body (its courtyard), a
/// pad's, track's, via's or drawing's copper, on the sides it is on (an inner
/// layer's copper is on both).
pub fn membership(s: &BoardShapes) -> Membership {
    judged(s, None).0
}

/// Each item's rooms before the pours are filled (#2216), for the rules a
/// fill is made with: [`membership`], each pour's by the outline it is
/// filled in (`outlines`: its ID, layer and area).
pub(crate) fn before_fill(
    s: &BoardShapes,
    outlines: &[(crate::id::Id, usize, Polygons)],
) -> Membership {
    let mut out = membership(s);
    if s.rooms.is_empty() {
        return out;
    }
    let opts = BodyOptions::default();
    let areas = areas_of(s, &opts);
    for (id, layer, area) in outlines {
        let shapes: Vec<Shape> = (area.polygons.iter())
            .filter_map(super::pour::region)
            .collect();
        let got = pour_rooms(&areas, sides_of(*layer, s.n()), shapes.iter(), &opts);
        if !got.touching.is_empty() {
            out.by.insert(format!("{}:pour/{id}", s.id), got);
        }
    }
    out
}

/// A board's rooms as areas, for copper not yet in its shapes (#2216).
pub(crate) struct Areas(Vec<(RoomInfo, Area)>);

impl Areas {
    pub(crate) fn of(rooms: Vec<RoomInfo>) -> Areas {
        let opts = BodyOptions::default();
        let of = |r: RoomInfo| {
            let a = Area::of(&r.shape, &opts);
            (r, a)
        };
        Areas(rooms.into_iter().map(of).collect())
    }

    /// The rooms an item of this shape, on these sides, lies in.
    pub(crate) fn of_item(&self, shape: &Shape, sides: [bool; 2]) -> Rooms {
        let areas = self.0.iter().map(|(r, a)| (r, a));
        item_rooms(areas, shape, sides, &BodyOptions::default())
    }
}

/// The sides a pad is in a room by, those it has copper on: a through pad
/// both, and one on inner layers alone both, as an inner layer's copper is.
pub(crate) fn pad_sides(top: bool, bottom: bool) -> [bool; 2] {
    match (top, bottom) {
        (false, false) => [true, true],
        on => on.into(),
    }
}

/// The sides a via is on: its outer ends, or both when it is buried.
pub(crate) fn via_sides(from: usize, to: usize, n: usize) -> [bool; 2] {
    match (from == 0, to + 1 >= n) {
        (false, false) => [true, true],
        on => on.into(),
    }
}

/// The rooms one item lies in, by its shape and the sides it is on.
fn item_rooms<'a>(
    areas: impl Iterator<Item = (&'a RoomInfo, &'a Area)>,
    shape: &Shape,
    sides: [bool; 2],
    opts: &BodyOptions,
) -> Rooms {
    let mut got = Rooms::default();
    let mut body: Option<Body> = None;
    for (r, a) in areas {
        if !holds_sides(r, sides) || !a.near(shape) {
            continue;
        }
        let b = body.get_or_insert_with(|| Body::of_shape(shape, opts));
        if a.holds(b) {
            got.inside.push(r.id.clone());
            got.touching.push(r.id.clone());
        } else if a.touches(b) {
            got.touching.push(r.id.clone());
        }
    }
    got
}

fn areas_of<'a>(s: &'a BoardShapes, opts: &BodyOptions) -> Vec<(&'a RoomInfo, Area)> {
    (s.rooms.iter())
        .map(|r| (r, Area::of(&r.shape, opts)))
        .collect()
}

/// The sides copper layer `l` of `n` is on: an inner one is on both.
fn sides_of(l: usize, n: usize) -> [bool; 2] {
    match l {
        0 => [true, false],
        l if l + 1 >= n => [false, true],
        _ => [true, true],
    }
}

/// A pour's rooms (ryueda 27.A), of its pieces: in a room when every one
/// is, touching when any is.
fn pour_rooms<'a>(
    areas: &[(&RoomInfo, Area)],
    sides: [bool; 2],
    pieces: impl Iterator<Item = &'a Shape> + Clone,
    opts: &BodyOptions,
) -> Rooms {
    let mut got = Rooms::default();
    for (r, a) in areas {
        if pieces.clone().next().is_none() || !holds_sides(r, sides) {
            continue;
        }
        let (mut inside, mut touching) = (true, false);
        for p in pieces.clone() {
            if !inside && touching {
                break;
            }
            if !a.near(p) {
                inside = false;
                continue;
            }
            let b = Body::of_shape(p, opts);
            if inside && a.holds(&b) {
                touching = true;
            } else {
                inside = false;
                touching = touching || a.touches(&b);
            }
        }
        if inside {
            got.inside.push(r.id.clone());
        }
        if touching {
            got.touching.push(r.id.clone());
        }
    }
    got
}

/// [`membership`], given the last check's and what the edit since changed,
/// and every reference whose rooms aren't the last one's (ryueda 27.B,
/// #2124). An item's rooms are its own shape's, side's and the rooms', so
/// only the items the edit names and the pours whose copper it changed are
/// asked again. An edit of a room is checked whole (`live`), with no last.
pub(crate) fn after(
    s: &BoardShapes,
    last: Arc<Membership>,
    edit: Option<&Dirty>,
) -> (Membership, Vec<String>) {
    match edit {
        Some(d) if last.known => judged(s, Some((Arc::unwrap_or_clone(last), d))),
        _ => {
            let now = membership(s);
            let changed = last.changed(&now);
            (now, changed)
        }
    }
}

/// What an edit asks again: the references it names, and those of the
/// tracks, vias and pours by ID (no reference is made of each of the
/// board's to ask).
struct Asked<'a> {
    refs: &'a BTreeSet<String>,
    tracks: BTreeSet<&'a str>,
    vias: BTreeSet<&'a str>,
    pours: BTreeSet<&'a str>,
}

impl<'a> Asked<'a> {
    fn of(d: &'a Dirty, board: &str) -> Asked<'a> {
        let ids = |kind: &str| -> BTreeSet<&'a str> {
            (d.refs.iter())
                .filter_map(|r| r.strip_prefix(board)?.strip_prefix(kind))
                .collect()
        };
        let mut out = Asked {
            refs: &d.refs,
            tracks: ids(":track/"),
            vias: ids(":via/"),
            pours: ids(":pour/"),
        };
        for o in &d.objs {
            match o {
                Obj::Track(id) => out.tracks.insert(id.as_str()),
                Obj::Via(id) => out.vias.insert(id.as_str()),
                _ => continue,
            };
        }
        out.pours.extend(d.keys.iter().filter_map(|k| match k {
            Key::Pour { id, .. } => Some(id.as_str()),
            _ => None,
        }));
        out
    }
}

fn judged(s: &BoardShapes, last: Option<(Membership, &Dirty)>) -> (Membership, Vec<String>) {
    let mut out = Membership {
        known: true,
        ..Membership::default()
    };
    if s.rooms.is_empty() {
        // No room is left: each item the last check had in one is changed.
        let was = last.map(|(l, _)| l.by.into_keys().collect());
        return (out, was.unwrap_or_default());
    }
    let opts = BodyOptions::default();
    let areas = areas_of(s, &opts);
    let board = s.rooms[0]
        .reference
        .split_once(":room/")
        .map_or("", |(b, _)| b)
        .to_owned();
    let n = s.n();
    // What the edit asks again leaves the last answers, to be put back
    // below by whatever still has rooms.
    let mut was: BTreeMap<String, Rooms> = BTreeMap::new();
    let asked = last.map(|(l, d)| {
        out.by = l.by;
        let a = Asked::of(d, &board);
        let named = (a.refs.iter().cloned())
            .chain(a.tracks.iter().map(|i| format!("{board}:track/{i}")))
            .chain(a.vias.iter().map(|i| format!("{board}:via/{i}")))
            .chain(a.pours.iter().map(|i| format!("{board}:pour/{i}")));
        for r in named {
            if let Some((k, v)) = out.by.remove_entry(&r) {
                was.insert(k, v);
            }
        }
        a
    });
    let mut now: BTreeMap<String, Rooms> = BTreeMap::new();
    let again = |r: &str| asked.as_ref().is_none_or(|a| a.refs.contains(r));
    let mut judge = |reference: String, shape: &Shape, sides: [bool; 2]| {
        let got = item_rooms(areas.iter().map(|(r, a)| (*r, a)), shape, sides, &opts);
        if !got.touching.is_empty() {
            now.insert(reference, got);
        }
    };
    for c in s.courtyards.iter().filter(|c| again(&c.owner)) {
        judge(c.owner.clone(), &c.shape, [!c.bottom, c.bottom]);
    }
    for p in s.pads.iter().filter(|p| again(&p.reference)) {
        judge(p.reference.clone(), &p.copper, pad_sides(p.top, p.bottom));
    }
    let asks = |ids: Option<&BTreeSet<&str>>, id: &str| ids.is_none_or(|i| i.contains(id));
    let tracks = asked.as_ref().map(|a| &a.tracks);
    for t in s.tracks.iter().filter(|t| asks(tracks, t.id.as_str())) {
        let sides = match t.layer {
            CopperLayer::Top => [true, false],
            CopperLayer::Bottom => [false, true],
            CopperLayer::Inner(_) => [true, true],
        };
        judge(format!("{board}:track/{}", t.id), &t.shape, sides);
    }
    let vias = asked.as_ref().map(|a| &a.vias);
    for v in s.vias.iter().filter(|v| asks(vias, v.id.as_str())) {
        judge(
            format!("{board}:via/{}", v.id),
            &v.shape,
            via_sides(v.from, v.to, n),
        );
    }
    // A board drawing's copper (ryueda 25.B); a part's graphics are its
    // part's.
    for g in &s.copper_graphics {
        if g.occurrence().is_none() && again(&g.reference) {
            judge(g.reference.clone(), &g.shape, sides_of(g.layer, n));
        }
    }
    let pours = asked.as_ref().map(|a| &a.pours);
    for f in s.pours.iter().filter(|f| asks(pours, f.id.as_str())) {
        let pieces = f.regions.iter().map(|r| &**r);
        let got = pour_rooms(&areas, sides_of(f.layer, n), pieces, &opts);
        if !got.touching.is_empty() {
            now.insert(format!("{board}:pour/{}", f.id), got);
        }
    }
    let changed = if asked.is_some() {
        let (was, now) = (&was, &now);
        (was.keys().filter(|r| !now.contains_key(*r)))
            .chain((now.iter()).filter_map(|(r, v)| (was.get(r) != Some(v)).then_some(r)))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    out.by.append(&mut now);
    (out, changed)
}

/// `room_outside` and `room_intruder` (ryueda 16.E): a part a room's
/// query names that isn't wholly inside it, and a part it doesn't name
/// inside a strict room. A room whose sides leave out the part's side
/// judges it as not belonging. Errors; each names the room and the part,
/// so an edit of either judges the pair again.
pub fn findings(
    s: &BoardShapes,
    rules: &super::rules::Rules,
    board: &str,
    scope: super::drc::Scope,
) -> Vec<super::drc::Finding> {
    use crate::error::Code;
    use crate::fault::Severity;
    let mut out = Vec::new();
    if s.rooms.is_empty() {
        return out;
    }
    let opts = BodyOptions::default();
    let labels = rules.labels();
    let bodies: Vec<Body> = s
        .courtyards
        .iter()
        .map(|c| Body::of_shape(&c.shape, &opts))
        .collect();
    for r in &s.rooms {
        let area = Area::of(&r.shape, &opts);
        for (c, body) in s.courtyards.iter().zip(&bodies) {
            if !scope.reference(&c.owner) && !scope.reference(&r.reference) {
                continue;
            }
            scope.judging();
            let side = if c.bottom {
                PlacementSide::Bottom
            } else {
                PlacementSide::Top
            };
            let named = r.parts.matches(&rules.subject_owner(&c.owner, &labels));
            let belongs = named && (r.sides.is_empty() || r.sides.contains(&side));
            let refs = vec![r.reference.clone(), c.owner.clone()];
            let details = json!({"room": r.reference, "part": c.owner});
            if belongs && !area.holds(body) {
                out.push(super::drc::finding(
                    Code::RoomOutside,
                    Severity::Error,
                    board,
                    refs,
                    format!(
                        "{} belongs in room {} and isn't wholly inside it",
                        c.owner, r.reference
                    ),
                    details,
                ));
            } else if !belongs && r.strict && area.touches(body) {
                let why = if named {
                    format!(
                        "{} is in strict room {} on a side it doesn't hold",
                        c.owner, r.reference
                    )
                } else {
                    format!(
                        "{} is in strict room {}, which it doesn't belong to",
                        c.owner, r.reference
                    )
                };
                out.push(super::drc::finding(
                    Code::RoomIntruder,
                    Severity::Error,
                    board,
                    refs,
                    why,
                    details,
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use serde_json::json;

    fn square() -> serde_json::Value {
        json!({"start": [0, 0], "edges": [
            {"type": "line", "to": [20000000, 0]},
            {"type": "line", "to": [20000000, 10000000]},
            {"type": "line", "to": [0, 10000000]},
            {"type": "line", "to": [0, 0]}]})
    }

    #[test]
    fn a_room_reads_and_writes_canonically() {
        let v = json!({"kind": ROOM_KIND, "format": 1, "contour": square(),
            "sides": ["top"], "parts": {"part": "U*"}, "strict": true});
        let r: Room = crate::doc::from_value(v.clone(), "r.json", ROOM_KIND, 1).unwrap();
        assert_eq!(r.sides, vec![PlacementSide::Top]);
        assert!(r.strict && r.holds(PlacementSide::Top) && !r.holds(PlacementSide::Bottom));
        assert_eq!(crate::doc::to_value(&r, ROOM_KIND, 1), v);
        assert!(judge(&r).is_empty());
        let plain = json!({"kind": ROOM_KIND, "format": 1, "contour": square(),
            "parts": {"part": "U*"}});
        let r: Room = crate::doc::from_value(plain.clone(), "r.json", ROOM_KIND, 1).unwrap();
        assert!(!r.strict && r.holds(PlacementSide::Bottom));
        assert_eq!(crate::doc::to_value(&r, ROOM_KIND, 1), plain);
    }

    use crate::board::drc::Scope;
    use crate::board::file::CopperLayer;
    use crate::board::rules::{PartFacts, Rules};
    use crate::board::testing::{MM, UM, board};

    fn rules_for(file: serde_json::Value, parts: &[&str]) -> Rules {
        let f = serde_json::from_value(file).unwrap();
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            Some(f),
            Default::default(),
        );
        for p in parts {
            r.parts.insert(
                p.to_lowercase(),
                PartFacts {
                    refdes: Some((*p).into()),
                    ..PartFacts::default()
                },
            );
        }
        r
    }

    #[test]
    fn a_rooms_part_outside_it_and_a_foreign_part_inside_are_errors() {
        let mut s = board(30 * MM, 20 * MM);
        s.room(
            "power",
            (0, 0, 10 * MM, 10 * MM),
            json!({"part": "U*"}),
            true,
        )
        .courtyard("U1", (14 * MM, 5 * MM), (4 * MM, 4 * MM), false)
        .courtyard("U2", (5 * MM, 5 * MM), (4 * MM, 4 * MM), false)
        .courtyard("U3", (10 * MM, 5 * MM), (4 * MM, 4 * MM), false)
        .courtyard("R1", (2 * MM, 2 * MM), (2 * MM, MM), false)
        .courtyard("R2", (20 * MM, 15 * MM), (2 * MM, MM), false);
        let rules = rules_for(json!({}), &["U1", "U2", "U3", "R1", "R2"]);
        let f = findings(&s, &rules, "b", Scope::All);
        let of = |c: Code| -> Vec<&str> {
            let mut v: Vec<&str> = f
                .iter()
                .filter(|x| x.code == c)
                .map(|x| x.details["part"].as_str().unwrap())
                .collect();
            v.sort();
            v
        };
        // U3 straddles the room's edge: not wholly inside.
        assert_eq!(of(Code::RoomOutside), ["b:U1", "b:U3"], "{f:#?}");
        assert_eq!(of(Code::RoomIntruder), ["b:R1"], "{f:#?}");
        assert!(
            f.iter()
                .all(|x| x.severity == crate::fault::Severity::Error)
        );
        assert_eq!(f[0].details["room"], "b:room/power");
        assert!(f[0].refs.contains(&"b:room/power".to_owned()));
        // Lenient, the room lets R1 be.
        s.rooms[0].strict = false;
        assert!(of_code(&findings(&s, &rules, "b", Scope::All), Code::RoomIntruder).is_empty());
        // A room for the bottom only judges a top part as not belonging.
        s.rooms[0].strict = true;
        s.rooms[0].sides = vec![PlacementSide::Bottom];
        let f = findings(&s, &rules, "b", Scope::All);
        assert!(of_code(&f, Code::RoomOutside).is_empty(), "{f:#?}");
        let mut intruders = of_code(&f, Code::RoomIntruder);
        intruders.sort();
        assert_eq!(intruders, ["b:R1", "b:U2", "b:U3"], "{f:#?}");
    }

    /// ryueda 27.B: given an edit, only what it names is asked again, the
    /// rest keeps its rooms, and what changed is named: a track moved out,
    /// a via moved in, a part gone, and a pour whose fill went.
    #[test]
    fn an_edit_carries_the_rooms_of_what_it_left() {
        let draw = |edited: bool| {
            let mut s = board(30 * MM, 20 * MM);
            let (track, via) = if edited { (20, 5) } else { (2, 20) };
            s.room("hv", (0, 0, 10 * MM, 10 * MM), json!({"part": "U*"}), false)
                .smd("r1", "1", (3 * MM, 3 * MM), (MM, MM), Some("a"))
                .courtyard("U1", (5 * MM, 5 * MM), (4 * MM, 4 * MM), false)
                .track(
                    "still",
                    "a",
                    CopperLayer::Top,
                    200 * UM,
                    &[(MM, 8 * MM), (4 * MM, 8 * MM)],
                )
                .track(
                    "moved",
                    "a",
                    CopperLayer::Top,
                    200 * UM,
                    &[(track * MM, 2 * MM), ((track + 3) * MM, 2 * MM)],
                )
                .via("v", "a", (via * MM, 5 * MM), 300 * UM, 600 * UM);
            if edited {
                s.courtyards.clear();
            }
            s
        };
        let (was, now) = (membership(&draw(false)), membership(&draw(true)));
        let mut d = Dirty::default();
        d.objs
            .insert(Obj::Track(crate::id::Id::parse("moved", "track").unwrap()));
        d.refs = ["b:via/v".to_owned(), "b:U1".to_owned()].into();
        let (mut last, mut want) = (was, now.clone());
        // A pour that was in the room and has no copper now; and an answer
        // the edit doesn't name, which stands, whatever it says.
        let there = Rooms {
            inside: vec!["hv".into()],
            touching: vec!["hv".into()],
        };
        last.by.insert("b:pour/p".into(), there.clone());
        d.keys.insert(Key::Pour {
            id: "p".into(),
            tile: (0, 0),
            n: 0,
        });
        last.by.insert("b:track/unasked".into(), there.clone());
        want.by.insert("b:track/unasked".into(), there);
        let (got, mut changed) = after(&draw(true), Arc::new(last), Some(&d));
        changed.sort();
        assert_eq!(got, want);
        assert_eq!(changed, ["b:U1", "b:pour/p", "b:track/moved", "b:via/v"]);
        assert!(got.by.contains_key("b:track/still"));
        // A last that was never worked out carries nothing.
        let (got, changed) = after(&draw(true), Default::default(), Some(&d));
        assert_eq!((got.clone(), changed.len()), (now, got.by.len()));
    }

    fn of_code(f: &[crate::board::drc::Finding], c: Code) -> Vec<String> {
        f.iter()
            .filter(|x| x.code == c)
            .map(|x| x.details["part"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn membership_is_inside_or_touching_on_the_rooms_sides() {
        let mut s = board(30 * MM, 20 * MM);
        s.room(
            "hv",
            (0, 0, 10 * MM, 10 * MM),
            json!({"everything": true}),
            false,
        )
        .courtyard("U1", (5 * MM, 5 * MM), (2 * MM, 2 * MM), false)
        .courtyard("U2", (10 * MM, 5 * MM), (2 * MM, 2 * MM), false)
        .courtyard("U3", (20 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        let m = membership(&s);
        let rooms = |r: &str| m.by.get(r).cloned().unwrap_or_default();
        assert_eq!(rooms("b:U1").inside, ["hv"]);
        assert_eq!(rooms("b:U1").touching, ["hv"]);
        assert!(rooms("b:U2").inside.is_empty());
        assert_eq!(rooms("b:U2").touching, ["hv"]);
        assert!(!m.by.contains_key("b:U3"));
        s.rooms[0].sides = vec![PlacementSide::Bottom];
        assert!(
            membership(&s).is_empty(),
            "a top part isn't in a bottom room"
        );
        assert!(membership(&board(10 * MM, 10 * MM)).is_empty());
    }

    /// ryueda 29: a through pad is on both sides, so a room of either
    /// holds it; it was in a bottom room alone.
    #[test]
    fn a_through_pad_is_in_a_room_of_either_side() {
        let mut s = board(30 * MM, 20 * MM);
        s.room(
            "hv",
            (0, 0, 10 * MM, 10 * MM),
            json!({"everything": true}),
            false,
        )
        .through("J1", "1", (5 * MM, 5 * MM), 2 * MM, MM, Some("a"))
        .smd("R1", "1", (2 * MM, 2 * MM), (MM, MM), Some("a"));
        // A pad on inner layers alone, as their other copper, is on both.
        let mut inner = s.pads[0].clone();
        inner.reference = "b:J1/2".into();
        (inner.top, inner.bottom, inner.inner) = (false, false, true);
        s.pads.push(inner);
        let mut held = |sides: Vec<PlacementSide>| -> Vec<String> {
            s.rooms[0].sides = sides;
            membership(&s).by.into_keys().collect()
        };
        assert_eq!(held(vec![]), ["b:J1/1", "b:J1/2", "b:R1/1"]);
        assert_eq!(
            held(vec![PlacementSide::Top]),
            ["b:J1/1", "b:J1/2", "b:R1/1"]
        );
        assert_eq!(held(vec![PlacementSide::Bottom]), ["b:J1/1", "b:J1/2"]);
    }

    /// ryueda 27.A: where no room holds anything, or there is none, an item
    /// is in no room; before rooms are worked out, nobody knows.
    #[test]
    fn an_item_is_in_no_room_once_rooms_are_known() {
        let q: crate::query::Query =
            serde_json::from_value(json!({"not": {"region": "hv"}})).unwrap();
        let mut rules = Rules::plain(&crate::board::preset::JLC_2L);
        let ask = |rules: &Rules| {
            let mut s = crate::query::Subject::default();
            rules.in_rooms(&mut s, "b:track/t");
            q.eval(&s)
        };
        assert_eq!(ask(&rules), None);
        let mut s = board(30 * MM, 20 * MM);
        rules.rooms = std::sync::Arc::new(membership(&s));
        assert_eq!(ask(&rules), Some(true));
        let all = json!({"everything": true});
        s.room("hv", (0, 0, 10 * MM, 10 * MM), all, false);
        rules.rooms = std::sync::Arc::new(membership(&s));
        assert!(rules.rooms.is_empty());
        assert_eq!(ask(&rules), Some(true));
    }

    #[test]
    fn a_room_scopes_a_rule() {
        let mut s = board(30 * MM, 20 * MM);
        // Two pairs of tracks 400 µm apart edge to edge: one pair in room
        // hv, the other outside it.
        s.room(
            "hv",
            (0, 0, 10 * MM, 10 * MM),
            json!({"everything": true}),
            false,
        )
        .track(
            "ta",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(MM, MM), (9 * MM, MM)],
        )
        .track(
            "tb",
            "b",
            CopperLayer::Top,
            200 * UM,
            &[(MM, 1600 * UM), (9 * MM, 1600 * UM)],
        )
        .track(
            "tc",
            "c",
            CopperLayer::Top,
            200 * UM,
            &[(12 * MM, MM), (20 * MM, MM)],
        )
        .track(
            "td",
            "d",
            CopperLayer::Top,
            200 * UM,
            &[(12 * MM, 1600 * UM), (20 * MM, 1600 * UM)],
        );
        let mut rules = rules_for(
            json!({"scoped": {"hv": {"priority": 1, "scope": {"region": "hv"},
                "set": {"clearance_nm": 1000000}}}}),
            &[],
        );
        rules.rooms = std::sync::Arc::new(membership(&s));
        let conn = crate::board::connect::connect("b", &s);
        let f = crate::board::drc::clearance(&conn, &rules, Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["rule"], "rule:hv");
        assert!(f[0].refs.iter().any(|r| r.ends_with("track/ta")), "{f:#?}");
        // A pair crossing the room's edge isn't in it, but touches it.
        let mut s = board(30 * MM, 20 * MM);
        s.room(
            "hv",
            (0, 0, 10 * MM, 10 * MM),
            json!({"everything": true}),
            false,
        )
        .track(
            "ta",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(8 * MM, MM), (14 * MM, MM)],
        )
        .track(
            "tb",
            "b",
            CopperLayer::Top,
            200 * UM,
            &[(8 * MM, 1600 * UM), (14 * MM, 1600 * UM)],
        );
        let conn = crate::board::connect::connect("b", &s);
        rules.rooms = std::sync::Arc::new(membership(&s));
        let f = crate::board::drc::clearance(&conn, &rules, Scope::All);
        assert!(f.is_empty(), "region asks for wholly inside: {f:#?}");
        let mut rules = rules_for(
            json!({"scoped": {"hv": {"priority": 1, "scope": {"touching": "hv"},
                "set": {"clearance_nm": 1000000}}}}),
            &[],
        );
        rules.rooms = std::sync::Arc::new(membership(&s));
        let f = crate::board::drc::clearance(&conn, &rules, Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["rule"], "rule:hv");
    }

    /// ryueda 27.A: a pour is in the rooms its fill is in, and its
    /// clearances follow them. The gap it is filled with doesn't yet
    /// (#2216), so a wider rule finds its neighbours too close.
    #[test]
    fn a_pour_is_in_the_rooms_its_fill_is_in() {
        use crate::board::file::{Contour, Op};
        use crate::board::pour::{Pour, fill_all};
        let mut s = board(40 * MM, 20 * MM);
        s.room(
            "hv",
            (0, 0, 20 * MM, 20 * MM),
            json!({"everything": true}),
            false,
        );
        // Filled in several tiles each: wholly in the room, across its
        // edge, and outside it, each with a track of another net beside.
        let pour = |x0: i64, x1: i64| Pour {
            whole: false,
            contour: Some(Contour {
                start: [x0, 2 * MM],
                edges: [[x1, 2 * MM], [x1, 14 * MM], [x0, 14 * MM], [x0, 2 * MM]]
                    .map(|to| Op::Line { to })
                    .to_vec(),
            }),
            islands: crate::board::pour::Islands::Keep,
            ..Pour::whole("gnd", CopperLayer::Top)
        };
        for (id, x) in [("tin", 2 * MM), ("tacross", 17 * MM), ("tout", 30 * MM)] {
            let y = 8 * MM;
            s.track(
                id,
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(x + MM, y), (x + 5 * MM, y)],
            );
        }
        let id = |x: &str| crate::id::Id::parse(x, "pour").unwrap();
        s.pours = fill_all(
            &[
                (id("in"), pour(MM, 14 * MM)),
                (id("across"), pour(16 * MM, 26 * MM)),
                (id("out"), pour(28 * MM, 38 * MM)),
            ],
            &s,
            &rules_for(json!({}), &[]),
            &crate::board::preset::JLC_2L,
            &[],
        );
        assert!(s.pours.iter().all(|p| p.regions.len() > 1), "in tiles");
        let m = membership(&s);
        let rooms = |r: &str| m.by.get(r).cloned().unwrap_or_default();
        assert_eq!(rooms("b:pour/in").inside, ["hv"]);
        assert_eq!(rooms("b:pour/in").touching, ["hv"]);
        assert!(rooms("b:pour/across").inside.is_empty());
        assert_eq!(rooms("b:pour/across").touching, ["hv"]);
        assert_eq!(rooms("b:pour/out"), Rooms::default());

        // Both rules, by what a plane or a pour is: the whole pour's is
        // asked against a pad or a via.
        let found = |s: &BoardShapes, scope: &serde_json::Value, set: &str| -> Vec<String> {
            let mut rules = rules_for(
                json!({"scoped": {"x": {"priority": 1,
                    "scope": {"all": [{"kind": "pour"}, scope]}, "set": {set: MM}}}}),
                &[],
            );
            rules.rooms = std::sync::Arc::new(membership(s));
            let conn = crate::board::connect::connect("b", s);
            let mut v: Vec<String> = crate::board::drc::clearance(&conn, &rules, Scope::All)
                .into_iter()
                .flat_map(|f| f.refs)
                .filter_map(|r| r.strip_prefix("b:pour/").map(str::to_owned))
                .collect();
            v.sort();
            v
        };
        for (scope, want) in [
            (json!({"region": "hv"}), &["in"][..]),
            (json!({"not": {"region": "hv"}}), &["across", "out"]),
            (json!({"touching": "hv"}), &["across", "in"]),
            (json!({"not": {"touching": "hv"}}), &["out"]),
        ] {
            assert_eq!(found(&s, &scope, "clearance_nm"), want, "{scope}");
        }

        // A plane inside one room and across the edge of another.
        let mut s = board(40 * MM, 20 * MM);
        let all = json!({"everything": true});
        s.room("half", (0, 0, 20 * MM, 20 * MM), all.clone(), false)
            .room("wide", (-MM, -MM, 41 * MM, 21 * MM), all, false)
            .via("v", "sig", (9 * MM, 9 * MM), 300 * UM, 600 * UM);
        s.pours = fill_all(
            &[(
                id("plane"),
                Pour {
                    islands: crate::board::pour::Islands::Keep,
                    ..Pour::whole("gnd", CopperLayer::Top)
                },
            )],
            &s,
            &rules_for(json!({}), &[]),
            &crate::board::preset::JLC_2L,
            &[],
        );
        for (scope, holds) in [
            (json!({"region": "wide"}), true),
            (json!({"not": {"region": "wide"}}), false),
            (json!({"region": "half"}), false),
            (json!({"touching": "half"}), true),
            (json!({"not": {"touching": "half"}}), false),
        ] {
            let got = found(&s, &scope, "plane_clearance_nm");
            assert_eq!(got.len(), usize::from(holds), "{scope}: {got:?}");
        }
    }

    #[test]
    fn a_rooms_parts_query_takes_part_terms_only() {
        let mut r: Room = serde_json::from_value(json!({"contour": square(),
            "parts": {"net": "GND"}, "sides": ["top", "top"]}))
        .unwrap();
        let f = judge(&r);
        let got: Vec<(Code, &str)> = f
            .iter()
            .map(|x| (x.error.code, x.error.details["pointer"].as_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                (Code::InvalidDocument, "/sides"),
                (Code::InvalidDocument, "/parts"),
            ]
        );
        r.contour.edges.truncate(1);
        assert_eq!(judge(&r)[0].error.code, Code::BoardContourInvalid);
    }
}
