//! `.kicad_mod` footprints (KiCad 6 to 9): every pad, graphic, keepout
//! and text field, in nanometres and millidegrees. KiCad's footprint y
//! axis points down and ryueda's up, so every y is negated: points,
//! drill offsets, a custom pad's primitives and a trapezoid's lean across
//! its height. Angles keep their sense (KiCad's turn counterclockwise as
//! drawn, as ryueda's do). Models are read as KiCad names them; the
//! import finds their files.

use super::anchor::{self, Hang};
use super::sexpr::{self, Sexpr, unreadable};
use super::{Notes, hidden, yes};
use crate::board::file::CopperLayer;
use crate::error::{Code, Error, Result};
use crate::footprint::{
    Anchor, Corner, Drill, Field, Fields, Flag, Footprint, Graphic, Keep, Keepout, LayerPad,
    Margins, Mount, Pad, PadKind, PadProperty, PadShape, PadStack, Shape, Thermal, Unused,
    ZoneConnect,
};
use crate::id::Id;
use crate::symbol::Point;
use std::collections::BTreeMap;

/// A 3D model as the footprint names it: its path as written (KiCad's
/// variables and all) and where it sits.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRef {
    pub path: String,
    pub offset_nm: [i64; 3],
    pub rotation_mdeg: [i64; 3],
    pub scale_ppm: [i64; 3],
}

/// A footprint file, read: the footprint (its models still to find) and
/// the models it names.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub footprint: Footprint,
    pub models: Vec<ModelRef>,
    /// A board's copy's place and pads' nets.
    pub board: Option<OnBoard>,
}

/// A generated ID: `<prefix><n>`.
fn gen_id(prefix: &str, n: usize) -> Id {
    Id::parse(&format!("{prefix}{n}"), "footprint object").expect("generated IDs are IDs")
}

/// A point `(at x y …)`, `(start x y)`, `(xy x y)`, its y negated.
fn point(node: &Sexpr, notes: &mut Notes) -> Result<Point> {
    Ok([notes.mm_at(node, 0, "x")?, -notes.mm_at(node, 1, "y")?])
}

fn point_of(node: &Sexpr, name: &str, notes: &mut Notes) -> Result<Point> {
    match node.child(name) {
        Some(c) => point(c, notes),
        None => Err(unreadable(node.pos(), format!("({name} …) is missing"))),
    }
}

/// The angle `(at x y angle)` gives, in millidegrees.
fn angle(at: &Sexpr, notes: &mut Notes) -> Result<i64> {
    match at.items().get(2) {
        Some(a) if a.text().is_some_and(|t| t != "unlocked") => notes.deg(a),
        _ => Ok(0),
    }
}

/// `(pts …)`'s points; an arc in a polygon's outline can't be held.
fn points(node: &Sexpr, notes: &mut Notes) -> Result<Vec<Point>> {
    let pts = node
        .child("pts")
        .ok_or_else(|| unreadable(node.pos(), "(pts …) is missing"))?;
    pts.items()
        .iter()
        .map(|p| match p.head() {
            Some("xy") => point(p, notes),
            Some("arc") => Err(unreadable(
                p.pos(),
                "a polygon with an arc in its outline; ryueda's polygons are straight",
            )),
            _ => Err(unreadable(p.pos(), "a polygon's points are (xy x y)")),
        })
        .collect()
}

/// A drawn line's width: `(stroke (width w))` (KiCad 7 on) or `(width w)`.
fn width(node: &Sexpr, notes: &mut Notes) -> Result<i64> {
    let w = node
        .child("stroke")
        .and_then(|s| s.child("width"))
        .or_else(|| node.child("width"));
    match w {
        Some(w) => notes.mm_at(w, 0, "the width"),
        None => Ok(0),
    }
}

/// Whether a shape is filled: `(fill yes)`, `(fill solid)`.
fn filled(node: &Sexpr) -> bool {
    node.child("fill")
        .and_then(|f| f.items().first())
        .and_then(Sexpr::text)
        .is_some_and(|t| t == "yes" || t == "solid")
}

/// A drawn shape, `fp_…` on a layer or `gr_…` in a custom pad: `None`
/// for something that isn't one.
pub(crate) fn shape(node: &Sexpr, kind: &str, notes: &mut Notes) -> Result<Option<Shape>> {
    Ok(Some(match kind {
        "line" => Shape::Line {
            start: point_of(node, "start", notes)?,
            end: point_of(node, "end", notes)?,
            width_nm: width(node, notes)?,
        },
        "rect" => Shape::Rect {
            start: point_of(node, "start", notes)?,
            end: point_of(node, "end", notes)?,
            width_nm: width(node, notes)?,
            fill: filled(node),
        },
        "arc" => {
            if node.child("mid").is_none() {
                return Err(unreadable(node.pos(), "an arc without its middle point"));
            }
            Shape::Arc {
                start: point_of(node, "start", notes)?,
                mid: point_of(node, "mid", notes)?,
                end: point_of(node, "end", notes)?,
                width_nm: width(node, notes)?,
            }
        }
        "circle" => {
            let center = point_of(node, "center", notes)?;
            let end = point_of(node, "end", notes)?;
            Shape::Circle {
                center,
                radius_nm: distance(center, end, notes),
                width_nm: width(node, notes)?,
                fill: filled(node),
            }
        }
        "poly" => Shape::Polygon {
            points: points(node, notes)?,
            width_nm: width(node, notes)?,
            fill: filled(node),
        },
        "curve" => {
            let p: [Point; 4] = points(node, notes)?
                .try_into()
                .map_err(|_| unreadable(node.pos(), "a Bézier has four points"))?;
            Shape::Bezier {
                points: p,
                width_nm: width(node, notes)?,
            }
        }
        _ => return Ok(None),
    }))
}

/// The distance from `a` to `b`, rounded to a whole nanometre, noted
/// when it isn't one already.
fn distance(a: Point, b: Point, notes: &mut Notes) -> i64 {
    let d = |i: usize| i128::from(b[i]) - i128::from(a[i]);
    let s = (d(0) * d(0) + d(1) * d(1)) as u128;
    let mut r = s.isqrt();
    // (r + ½)² = r² + r + ¼, so s past r² + r rounds up; a square root
    // is never exactly a half.
    if s > r * r + r {
        r += 1;
    }
    if r * r != s {
        notes.rounded.insert(format!("radius {}", s.isqrt()));
    }
    r as i64
}

/// ryueda's character width for KiCad's: 8/11 of it, to the nearest
/// nanometre. KiCad's is what a character advances by on the whole, the
/// gap after it included; ryueda's font's is its box alone, 8 units of
/// the 11 (#2190).
pub(crate) fn char_width(kicad: i64) -> i64 {
    (kicad * 8 + kicad.signum() * 5) / 11
}

/// The text of a footprint `(fp_text …)` or `(property …)` as a field:
/// `None` when its layer has no equivalent.
pub(crate) fn field(node: &Sexpr, notes: &mut Notes) -> Result<Option<Field>> {
    let at = node
        .child("at")
        .ok_or_else(|| unreadable(node.pos(), "(at …) is missing"))?;
    let Some(layer) = one_layer(node, notes)? else {
        return Ok(None);
    };
    let font = node.child("effects").and_then(|e| e.child("font"));
    let (size, thickness) = match font {
        Some(f) => (
            match f.child("size") {
                // KiCad writes (size height width).
                Some(s) => [
                    char_width(notes.mm_at(s, 1, "the width")?),
                    notes.mm_at(s, 0, "the height")?,
                ],
                None => [char_width(1_000_000), 1_000_000],
            },
            match f.child("thickness") {
                Some(t) => notes.mm_at(t, 0, "the thickness")?,
                None => 0,
            },
        ),
        None => ([char_width(1_000_000), 1_000_000], 0),
    };
    Ok(Some(Field {
        layer: layer.to_owned(),
        at: point(at, notes)?,
        rotation_mdeg: angle(at, notes)?,
        size_nm: size,
        thickness_nm: thickness,
        hidden: hidden(node),
        // In the footprint's frame text reads unmirrored unless KiCad's
        // `(justify … mirror)` says otherwise (#1814); a board's text and
        // a bottom part's are judged against their own defaults where
        // they are read.
        mirrored: mirror_word(node).then_some(true),
    }))
}

/// Whether a text's `(effects (justify …))` holds `mirror`.
pub(crate) fn mirror_word(node: &Sexpr) -> bool {
    node.child("effects")
        .and_then(|e| e.child("justify"))
        .is_some_and(|j| j.items().iter().any(|x| x.text() == Some("mirror")))
}

/// The one layer `(layer "L")` names: `None` (noted) when it has no
/// ryueda equivalent.
pub(crate) fn one_layer(node: &Sexpr, notes: &mut Notes) -> Result<Option<&'static str>> {
    let l = node
        .child("layer")
        .ok_or_else(|| unreadable(node.pos(), "(layer …) is missing"))?
        .arg(0, "the layer")?;
    match super::layers(l).as_deref() {
        Some([one]) => Ok(Some(one)),
        _ => {
            notes.unmapped.insert(l.to_owned());
            Ok(None)
        }
    }
}

/// `(layers …)`'s layers, those with no equivalent noted and left out.
fn many_layers(node: &Sexpr, notes: &mut Notes) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in node.items().iter().filter_map(Sexpr::text) {
        match super::layers(l) {
            Some(ls) => {
                for x in ls {
                    if !out.iter().any(|o| o == x) {
                        out.push(x.to_owned());
                    }
                }
            }
            None => {
                notes.unmapped.insert(l.to_owned());
            }
        }
    }
    out
}

/// A margin setting, if `node` is one: true when taken.
fn margin(m: &mut Margins, node: &Sexpr, notes: &mut Notes) -> Result<bool> {
    let v = |notes: &mut Notes| notes.mm_at(node, 0, "the margin");
    match node.head() {
        Some("solder_mask_margin") => m.mask_margin_nm = Some(v(notes)?),
        Some("solder_paste_margin") => m.paste_margin_nm = Some(v(notes)?),
        Some("solder_paste_margin_ratio" | "solder_paste_ratio") => {
            let r = node
                .items()
                .first()
                .ok_or_else(|| unreadable(node.pos(), "the ratio is missing"))?;
            m.paste_ratio_ppm = Some(notes.scaled(r, 1_000_000)?);
        }
        Some("clearance") => m.clearance_nm = Some(v(notes)?),
        Some("zone_connect") => {
            m.zone_connect = Some(match node.arg(0, "the connection")? {
                "0" => ZoneConnect::None,
                "1" => ZoneConnect::Thermal,
                "2" => ZoneConnect::Solid,
                "3" => ZoneConnect::ThermalThrough,
                t => {
                    return Err(unreadable(
                        node.pos(),
                        format!("zone_connect {t} isn't KiCad's"),
                    ));
                }
            })
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Reads a `.kicad_mod` file. A KiCad 5 `(module …)` is
/// `kicad_legacy_unsupported`.
pub fn read(text: &str, notes: &mut Notes) -> Result<Read> {
    let top = sexpr::parse(text)?;
    read_node(&top, notes, false)
}

/// Where a board places an embedded footprint, and its pads' nets: what
/// a library footprint doesn't have.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OnBoard {
    pub at: Point,
    pub angle_mdeg: i64,
    pub bottom: bool,
    /// The symbol it realises: `/<sheet uuid>…/<symbol uuid>`.
    pub path: Option<String>,
    pub uuid: String,
    /// Each pad's net, by pad (in `pads` order: `p1`, `p2`, …).
    pub pad_nets: Vec<(String, super::pcb::NetId)>,
    /// The Reference and Value properties' text.
    pub reference: String,
    pub value: String,
    /// How its fields and its texts, by graphic, hang from their places.
    pub anchors: Anchors,
    /// The fields as KiCad draws them on this part, in the footprint's
    /// frame (`embedded::library_form` fills it): centred for their own
    /// strings and never upside down.
    pub shown: Fields,
    /// KiCad's attributes (`smd`, `board_only`, `exclude_from_bom`, `dnp`).
    pub attributes: Vec<String>,
}

/// The anchors of a footprint's texts (#2398).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anchors {
    pub reference: Hang,
    pub value: Hang,
    pub texts: BTreeMap<Id, Hang>,
}

impl Anchors {
    /// Turns a footprint's texts, read at KiCad's places, into ryueda's
    /// centred ones. `turn` gives the angle of a text in its place's frame
    /// from the file's; its last argument says whether it is a user text on
    /// silkscreen or copper. A field is as long as an unplaced one, and so
    /// is `${REFERENCE}` in a text: a footprint is one whatever its parts
    /// are called.
    pub(super) fn centre(&self, f: &mut Footprint, turn: impl Fn(&Hang, i64, bool) -> i64) {
        for (fl, a, text) in [
            (&mut f.fields.reference, &self.reference, anchor::REFERENCE),
            (&mut f.fields.value, &self.value, anchor::VALUE),
        ] {
            if let Some(fl) = fl {
                fl.rotation_mdeg = turn(a, fl.rotation_mdeg, false);
                hang(fl, a, text);
            }
        }
        for (id, a) in &self.texts {
            let Some(g) = f.graphics.get_mut(id) else {
                continue;
            };
            let made = g.layer.starts_with("silk") || g.layer.starts_with("copper");
            if let Shape::Text {
                text,
                at,
                rotation_mdeg,
                size_nm,
                thickness_nm,
                ..
            } = &mut g.shape
            {
                *rotation_mdeg = turn(a, *rotation_mdeg, made);
                let shown = crate::board::text::substitute(text, anchor::REFERENCE, anchor::VALUE);
                *at = a.centre(&shown, *at, *rotation_mdeg, *size_nm, *thickness_nm);
            }
        }
    }
}

/// A field read at KiCad's place, centred on what it shows.
pub(super) fn hang(fl: &mut Field, a: &Hang, text: &str) {
    fl.at = a.centre(text, fl.at, fl.rotation_mdeg, fl.size_nm, fl.thickness_nm);
}

/// A footprint list, a library file's (`embedded` false) or a board's
/// (true: its place, side, path and pads' nets read into
/// [`Read::board`], its pads' and texts' angles still the board's).
pub fn read_node(top: &Sexpr, notes: &mut Notes, embedded: bool) -> Result<Read> {
    let mut board = OnBoard::default();
    match top.head() {
        Some("footprint") => {}
        Some("module") => {
            return Err(Error::new(
                Code::KicadLegacyUnsupported,
                "a KiCad 5 footprint (module); open and save it in KiCad 6 or later",
            ));
        }
        _ => return Err(unreadable(top.pos(), "not a KiCad footprint (footprint …)")),
    }
    if !embedded {
        super::version(top, super::FOOTPRINT_VERSION, notes)?;
    }
    let mut f = Footprint {
        height_nm: None,
        standoff_nm: None,
        jumpers: Vec::new(),
        net_ties: Vec::new(),
        assembly: Default::default(),
        name: top.arg(0, "the footprint's name")?.to_owned(),
        description: String::new(),
        tags: Vec::new(),
        mount: Mount::Unspecified,
        flags: Vec::new(),
        margins: Margins::default(),
        pads: BTreeMap::new(),
        graphics: BTreeMap::new(),
        keepouts: BTreeMap::new(),
        fields: Fields::default(),
        models: Vec::new(),
    };
    let mut models = Vec::new();
    // KiCad 10's jumpered pads (ryueda 22.C), joined once the pads are read.
    let mut jumper_groups: Vec<Vec<String>> = Vec::new();
    let mut duplicate_jumpers = false;
    let mut net_tie_groups: Vec<Vec<String>> = Vec::new();
    for node in top.items().iter().skip(1) {
        let Some(head) = node.head() else {
            // KiCad 6 writes `locked` and `placed` bare.
            if matches!(node.text(), Some("locked" | "placed")) {
                continue;
            }
            return Err(unreadable(node.pos(), "a list was expected"));
        };
        if margin(&mut f.margins, node, notes)? {
            continue;
        }
        match head {
            "layer" => {
                let l = node.arg(0, "the footprint's layer")?;
                if embedded && l == "B.Cu" {
                    board.bottom = true;
                } else if l != "F.Cu" {
                    return Err(unreadable(
                        node.pos(),
                        format!("a library footprint is on F.Cu, not {l}"),
                    ));
                }
            }
            "descr" => f.description = node.arg(0, "the description")?.to_owned(),
            "tags" => {
                f.tags = node
                    .arg(0, "the tags")?
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect()
            }
            "attr" => {
                if embedded {
                    board.attributes = node
                        .items()
                        .iter()
                        .filter_map(Sexpr::text)
                        .map(str::to_owned)
                        .collect();
                }
                attributes(&mut f, node, notes)
            }
            "at" if embedded => {
                board.at = point(node, notes)?;
                board.angle_mdeg = angle(node, notes)?;
            }
            "path" if embedded => board.path = Some(node.arg(0, "the path")?.to_owned()),
            "uuid" | "tstamp" if embedded => {
                board.uuid = node.arg(0, "the uuid").unwrap_or_default().to_owned()
            }
            "sheetname" | "sheetfile" if embedded => {}
            "property" => {
                let (name, value) = (node.arg(0, "the name")?, node.arg(1, "the value")?);
                match name {
                    "Reference" => {
                        board.reference = value.to_owned();
                        board.anchors.reference = Hang::read(node);
                        f.fields.reference = field(node, notes)?
                    }
                    "Value" => {
                        board.value = value.to_owned();
                        board.anchors.value = Hang::read(node);
                        f.fields.value = field(node, notes)?
                    }
                    // A board's copy carries its symbol's fields.
                    _ if embedded => {}
                    _ if value.is_empty() => {}
                    _ => notes.ignore(format!("property.{name}")),
                }
            }
            "fp_text" => match node.arg(0, "the text's kind")? {
                "reference" => {
                    board.anchors.reference = Hang::read(node);
                    f.fields.reference = field(node, notes)?
                }
                "value" => {
                    board.anchors.value = Hang::read(node);
                    f.fields.value = field(node, notes)?
                }
                _ => {
                    if let Some(g) = user_text(node, notes)? {
                        let id = gen_id("g", f.graphics.len() + 1);
                        board.anchors.texts.insert(id.clone(), Hang::read(node));
                        f.graphics.insert(id, g);
                    }
                }
            },
            "pad" => {
                let id = gen_id("p", f.pads.len() + 1);
                if embedded {
                    board
                        .pad_nets
                        .push((id.to_string(), super::pcb::net_of(node)));
                }
                f.pads.insert(id, pad(node, notes)?);
            }
            "zone" => {
                if let Some(k) = keepout(node, notes)? {
                    let id = gen_id("k", f.keepouts.len() + 1);
                    f.keepouts.insert(id, k);
                }
            }
            "model" => models.push(model(node, notes)?),
            h if h.starts_with("fp_") => {
                let Some(s) = shape(node, &h[3..], notes)? else {
                    notes.ignore(h);
                    continue;
                };
                let Some(layer) = one_layer(node, notes)? else {
                    continue;
                };
                let id = gen_id("g", f.graphics.len() + 1);
                f.graphics.insert(
                    id,
                    Graphic {
                        layer: layer.to_owned(),
                        shape: s,
                    },
                );
            }
            // KiCad's bookkeeping.
            "version" | "generator" | "generator_version" | "uuid" | "tstamp" | "tedit"
            | "locked" | "placed" => {}
            "embedded_fonts" if !yes(node) => {}
            "jumper_pad_groups" => {
                for g in node.items() {
                    // `("1" "2")`: a list with no head, every element a number.
                    let all: &[Sexpr] = match g {
                        Sexpr::List(all, _) => all,
                        _ => &[],
                    };
                    let group: Vec<String> = all
                        .iter()
                        .filter_map(Sexpr::text)
                        .map(str::to_owned)
                        .collect();
                    if !group.is_empty() {
                        jumper_groups.push(group);
                    }
                }
            }
            "duplicate_pad_numbers_are_jumpers" => duplicate_jumpers = yes(node),
            // `"1,2"`, `"1, 2, 3"`: each string a group (ryueda 16.E).
            "net_tie_pad_groups" => {
                for g in node.items().iter().filter_map(Sexpr::text) {
                    let group: Vec<String> = g
                        .split(',')
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned)
                        .collect();
                    if !group.is_empty() {
                        net_tie_groups.push(group);
                    }
                }
            }
            h => notes.ignore(h),
        }
    }
    jumpers(&mut f, jumper_groups, duplicate_jumpers, notes);
    net_ties(&mut f, net_tie_groups, notes);
    // ryueda 16.G: a board's copy of a footprint from KiCad's `TestPoint`
    // library is a test point. A `pad_prop_testpoint` pad is one by its
    // own property, and its footprint's other pads aren't (#2075).
    if f.name
        .split_once(':')
        .is_some_and(|(lib, _)| lib == TESTPOINT_LIBRARY)
    {
        mark_testpoint(&mut f);
    }
    if embedded {
        // A board's pads carry their nets and pins: board data, not the
        // footprint's.
        notes.ignored.retain(|x| {
            !matches!(
                x.as_str(),
                "pad.net"
                    | "pad.pintype"
                    | "pad.pinfunction"
                    | "pad.teardrops"
                    | "pad.zone_connect"
            )
        });
    } else {
        board.anchors.centre(&mut f, |_, a, _| a);
    }
    Ok(Read {
        footprint: f,
        models,
        board: embedded.then_some(board),
    })
}

/// KiCad's test point footprint library's nickname (ryueda 16.G).
pub const TESTPOINT_LIBRARY: &str = "TestPoint";

/// `f` flagged a test point, once (ryueda 16.G).
pub fn mark_testpoint(f: &mut Footprint) {
    if !f.flags.contains(&Flag::Testpoint) {
        f.flags.push(Flag::Testpoint);
    }
}

/// The footprint's jumper groups: each of KiCad's `jumper_pad_groups`
/// with the numbers its pads have (a number it lacks said, a group left
/// with fewer than two left out), and with `duplicate_pad_numbers_are_jumpers`
/// a group of one number for every number two pads share.
fn jumpers(f: &mut Footprint, groups: Vec<Vec<String>>, duplicates: bool, notes: &mut Notes) {
    let numbers: std::collections::BTreeSet<String> =
        f.pads.values().filter_map(|p| p.number.clone()).collect();
    for g in groups {
        let (kept, gone): (Vec<String>, Vec<String>) =
            g.into_iter().partition(|n| numbers.contains(n));
        for n in gone {
            notes.ignore(format!("jumper_pad_groups.{n}"));
        }
        if kept.len() >= 2 {
            f.jumpers.push(kept);
        }
    }
    if duplicates {
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for p in f.pads.values() {
            if let Some(n) = p.number.as_deref() {
                *count.entry(n).or_default() += 1;
            }
        }
        let shared: Vec<String> = count
            .into_iter()
            .filter(|(_, c)| *c >= 2)
            .map(|(n, _)| n.to_owned())
            .collect();
        for n in shared {
            if f.jumper_of(&n).is_none() {
                f.jumpers.push(vec![n]);
            }
        }
    }
}

/// The footprint's net ties: each of KiCad's `net_tie_pad_groups` with
/// the numbers its pads have (a number it lacks said, a group left with
/// fewer than two left out), as [`jumpers`] keeps its groups (ryueda 16.E).
fn net_ties(f: &mut Footprint, groups: Vec<Vec<String>>, notes: &mut Notes) {
    let numbers: std::collections::BTreeSet<String> =
        f.pads.values().filter_map(|p| p.number.clone()).collect();
    for g in groups {
        let (kept, gone): (Vec<String>, Vec<String>) =
            g.into_iter().partition(|n| numbers.contains(n));
        for n in gone {
            notes.ignore(format!("net_tie_pad_groups.{n}"));
        }
        if kept.len() >= 2 {
            f.net_ties.push(kept);
        }
    }
}

fn attributes(f: &mut Footprint, node: &Sexpr, notes: &mut Notes) {
    for a in node.items().iter().filter_map(Sexpr::text) {
        let flag = match a {
            "smd" => {
                f.mount = Mount::Smd;
                continue;
            }
            "through_hole" => {
                f.mount = Mount::Through;
                continue;
            }
            "board_only" | "virtual" => Flag::BoardOnly,
            "exclude_from_pos_files" => Flag::ExcludeFromPos,
            "exclude_from_bom" => Flag::ExcludeFromBom,
            "allow_missing_courtyard" => Flag::AllowMissingCourtyard,
            "allow_soldermask_bridges" => Flag::AllowSoldermaskBridges,
            "dnp" => Flag::Dnp,
            other => {
                notes.ignore(format!("attr.{other}"));
                continue;
            }
        };
        if !f.flags.contains(&flag) {
            f.flags.push(flag);
        }
    }
}

/// A text as KiCad draws it: a line break that ends it starts no line of
/// its own (lpddr4-test-board's "LPDDR4 Test Board\\n" is one line).
pub(crate) fn drawn_text(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

/// A user text `(fp_text user …)`: `None` off any equivalent layer.
pub(crate) fn user_text(node: &Sexpr, notes: &mut Notes) -> Result<Option<Graphic>> {
    let Some(fl) = field(node, notes)? else {
        return Ok(None);
    };
    Ok(Some(Graphic {
        layer: fl.layer,
        shape: Shape::Text {
            text: drawn_text(node.arg(1, "the text")?).to_owned(),
            at: fl.at,
            rotation_mdeg: fl.rotation_mdeg,
            size_nm: fl.size_nm,
            thickness_nm: fl.thickness_nm,
            hidden: fl.hidden,
            mirrored: fl.mirrored,
            justify: None,
            outline: None,
        },
    }))
}

fn pad(node: &Sexpr, notes: &mut Notes) -> Result<Pad> {
    let number = node.arg(0, "the pad's number")?;
    let kind = match node.arg(1, "the pad's type")? {
        "smd" => PadKind::Smd,
        "thru_hole" => PadKind::Through,
        "connect" => PadKind::Connector,
        "np_thru_hole" => PadKind::Npth,
        t => {
            return Err(unreadable(
                node.pos(),
                format!("pad type {t:?} isn't KiCad's"),
            ));
        }
    };
    let form = node.arg(2, "the pad's shape")?;
    let at = node
        .child("at")
        .ok_or_else(|| unreadable(node.pos(), "(at …) is missing"))?;
    let size = node
        .child("size")
        .ok_or_else(|| unreadable(node.pos(), "(size …) is missing"))?;
    let mut p = Pad {
        stack: None,
        unused: Default::default(),
        paste: None,
        number: (!number.is_empty()).then(|| number.to_owned()),
        kind,
        shape: PadShape::Rect,
        at: point(at, notes)?,
        rotation_mdeg: angle(at, notes)?,
        size: [
            notes.mm_at(size, 0, "the width")?,
            notes.mm_at(size, 1, "the height")?,
        ],
        drill: None,
        layers: Vec::new(),
        margins: Margins::default(),
        thermal: None,
        property: None,
        die_length_nm: None,
    };
    let ratio = |name: &str, notes: &mut Notes| -> Result<i64> {
        match node.child(name).and_then(|r| r.items().first()) {
            Some(r) => notes.scaled(r, 1_000_000),
            None => Ok(0),
        }
    };
    let corners: Vec<Corner> = match node.child("chamfer") {
        Some(c) => c
            .items()
            .iter()
            .filter_map(Sexpr::text)
            .map(|t| match t {
                "top_left" => Ok(Corner::TopLeft),
                "top_right" => Ok(Corner::TopRight),
                "bottom_left" => Ok(Corner::BottomLeft),
                "bottom_right" => Ok(Corner::BottomRight),
                t => Err(unreadable(c.pos(), format!("corner {t:?} isn't KiCad's"))),
            })
            .collect::<Result<_>>()?,
        None => Vec::new(),
    };
    p.shape = match form {
        "circle" => PadShape::Circle,
        "rect" | "roundrect" if !corners.is_empty() => PadShape::Chamfered {
            ratio_ppm: ratio("chamfer_ratio", notes)?,
            corners,
            round_ratio_ppm: if form == "roundrect" {
                ratio("roundrect_rratio", notes)?
            } else {
                0
            },
        },
        "rect" => PadShape::Rect,
        "oval" => PadShape::Oval,
        "roundrect" => PadShape::Roundrect {
            ratio_ppm: ratio("roundrect_rratio", notes)?,
        },
        "trapezoid" => {
            let d = node.child("rect_delta");
            let delta = match d {
                // The lean across the height turns with the y axis.
                Some(d) => [notes.mm_at(d, 0, "dx")?, -notes.mm_at(d, 1, "dy")?],
                None => [0, 0],
            };
            PadShape::Trapezoid { delta }
        }
        "custom" => {
            let anchor = match node
                .child("options")
                .and_then(|o| o.child("anchor"))
                .and_then(|a| a.items().first())
                .and_then(Sexpr::text)
            {
                Some("circle") => Anchor::Circle,
                _ => Anchor::Rect,
            };
            let mut primitives = Vec::new();
            if let Some(list) = node.child("primitives") {
                for g in list.items() {
                    let kind = g.head().and_then(|h| h.strip_prefix("gr_")).unwrap_or("");
                    match shape(g, kind, notes)? {
                        Some(s) => primitives.push(s),
                        None => notes.ignore(format!("pad.primitives.{}", g.head().unwrap_or("?"))),
                    }
                }
            }
            PadShape::Custom { anchor, primitives }
        }
        t => {
            return Err(unreadable(
                node.pos(),
                format!("pad shape {t:?} isn't KiCad's"),
            ));
        }
    };
    let (mut spoke, mut gap, mut turn) = (None, None, None);
    let mut keep_ends = false;
    for c in node.items().iter().skip(3) {
        if margin(&mut p.margins, c, notes)? {
            continue;
        }
        match c.head() {
            Some("drill") => {
                if matches!(kind, PadKind::Through | PadKind::Npth) {
                    p.drill = Some(drill(c, notes)?);
                } else {
                    notes.ignore("pad.drill");
                }
            }
            Some("layers") => p.layers = many_layers(c, notes),
            Some("property") => {
                p.property = match c.arg(0, "the pad's property")? {
                    "pad_prop_bga" => Some(PadProperty::Bga),
                    "pad_prop_fiducial_glob" => Some(PadProperty::FiducialGlobal),
                    "pad_prop_fiducial_loc" => Some(PadProperty::FiducialLocal),
                    "pad_prop_testpoint" => Some(PadProperty::Testpoint),
                    "pad_prop_heatsink" => Some(PadProperty::Heatsink),
                    "pad_prop_castellated" => Some(PadProperty::Castellated),
                    "pad_prop_mechanical" => Some(PadProperty::Mechanical),
                    "none" => None,
                    other => {
                        notes.ignore(format!("pad.property.{other}"));
                        None
                    }
                }
            }
            Some("die_length") => p.die_length_nm = Some(notes.mm_at(c, 0, "the die length")?),
            Some("thermal_bridge_width" | "thermal_width") => {
                spoke = Some(notes.mm_at(c, 0, "the spoke's width")?)
            }
            Some("thermal_gap") => gap = Some(notes.mm_at(c, 0, "the thermal gap")?),
            Some("thermal_bridge_angle") => {
                turn = Some(match c.items().first() {
                    Some(a) => notes.deg(a)?,
                    None => return Err(unreadable(c.pos(), "the angle is missing")),
                })
            }
            // Taken above, or KiCad's bookkeeping.
            Some(
                "at" | "size" | "roundrect_rratio" | "chamfer_ratio" | "chamfer" | "rect_delta"
                | "primitives" | "uuid" | "tstamp" | "locked",
            ) => {}
            Some("options") => {
                let convex = c
                    .child("clearance")
                    .and_then(|x| x.items().first())
                    .and_then(Sexpr::text)
                    == Some("convexhull");
                if convex {
                    notes.ignore("pad.options.clearance");
                }
            }
            // Its copper where nothing of its net connects (ryueda 22.B).
            // Only a through pad has copper on more than one layer.
            Some("remove_unused_layers") => {
                if yes(c) && kind == PadKind::Through && p.unused.is_keep() {
                    p.unused = Unused::Remove;
                }
            }
            Some("keep_end_layers") => keep_ends = yes(c),
            // KiCad's record of where zones meet the pad: ryueda judges
            // that again from the pours (`board::shapes::flashed`).
            Some("zone_layer_connections") => {}
            Some("padstack") if kind == PadKind::Through => p.stack = padstack(c, notes)?,
            Some("padstack") => notes.ignore("pad.padstack"),
            Some(h) => notes.ignore(format!("pad.{h}")),
            None => {
                if c.text() != Some("locked") {
                    return Err(unreadable(c.pos(), "a list was expected"));
                }
            }
        }
    }
    if keep_ends && p.unused == Unused::Remove {
        p.unused = Unused::RemoveKeepEnds;
    }
    if spoke.is_some() || gap.is_some() || turn.is_some() {
        p.thermal = Some(Thermal {
            spoke_nm: spoke.unwrap_or(0),
            gap_nm: gap.unwrap_or(0),
            angle_mdeg: turn,
        });
    }
    Ok(p)
}

/// KiCad 9's `padstack` (ryueda 22.B, #1402): `front_inner_back`'s
/// `Inner` and `B.Cu`, or `custom`'s named layers, each `(shape …)
/// (size w h)`, a roundrect's `(roundrect_rratio r)` beside them.
fn padstack(node: &Sexpr, notes: &mut Notes) -> Result<Option<PadStack>> {
    let mut s = PadStack::default();
    for l in node.items().iter().filter(|c| c.head() == Some("layer")) {
        let Some(name) = l.items().first().and_then(Sexpr::text) else {
            continue;
        };
        let Some(size) = l.child("size") else {
            continue;
        };
        let size = [
            notes.mm_at(size, 0, "the width")?,
            notes.mm_at(size, 1, "the height")?,
        ];
        let shape = match l
            .child("shape")
            .and_then(|x| x.items().first())
            .and_then(Sexpr::text)
        {
            Some("circle") if size[0] == size[1] => PadShape::Circle,
            Some("circle" | "oval") => PadShape::Oval,
            Some("rect") => PadShape::Rect,
            Some("roundrect") => PadShape::Roundrect {
                ratio_ppm: match l.child("roundrect_rratio").and_then(|r| r.items().first()) {
                    Some(r) => notes.scaled(r, 1_000_000)?,
                    None => 0,
                },
            },
            Some(other) => {
                notes.ignore(format!("pad.padstack.shape.{other}"));
                PadShape::Rect
            }
            None => PadShape::Circle,
        };
        let lp = LayerPad { shape, size };
        match name {
            "Inner" => s.inner = Some(lp),
            "B.Cu" => s.bottom = Some(lp),
            "F.Cu" => {}
            n => match n
                .strip_suffix(".Cu")
                .and_then(|k| CopperLayer::parse(&k.to_ascii_lowercase()))
            {
                Some(cl) => {
                    s.layers.insert(cl, lp);
                }
                None => notes.ignore(format!("pad.padstack.layer.{n}")),
            },
        }
    }
    Ok((s.inner.is_some() || s.bottom.is_some() || !s.layers.is_empty()).then_some(s))
}

/// `(drill D)`, `(drill oval W H)`, each with an optional `(offset x y)`.
fn drill(node: &Sexpr, notes: &mut Notes) -> Result<Drill> {
    let offset = match node.child("offset") {
        Some(o) => point(o, notes)?,
        None => [0, 0],
    };
    let nums: Vec<&Sexpr> = node
        .items()
        .iter()
        .filter(|s| matches!(s, Sexpr::Atom(t, _) if t != "oval"))
        .collect();
    let first = nums
        .first()
        .ok_or_else(|| unreadable(node.pos(), "the drill's size is missing"))?;
    let w = notes.mm(first)?;
    if node.has_atom("oval") {
        let h = match nums.get(1) {
            Some(h) => notes.mm(h)?,
            None => w,
        };
        return Ok(Drill::Slot {
            size: [w, h],
            offset,
        });
    }
    Ok(Drill::Round {
        diameter_nm: w,
        offset,
    })
}

/// A keepout zone: `None` (noted) for a zone that keeps nothing out,
/// which a library has no use for.
fn keepout(node: &Sexpr, notes: &mut Notes) -> Result<Option<Keepout>> {
    let Some(k) = node.child("keepout") else {
        notes.ignore("zone");
        return Ok(None);
    };
    let mut keeps = Vec::new();
    for rule in k.items() {
        let (Some(what), Ok(how)) = (rule.head(), rule.arg(0, "the rule")) else {
            continue;
        };
        if how != "not_allowed" {
            continue;
        }
        match what {
            "tracks" => keeps.push(Keep::Tracks),
            "vias" => keeps.push(Keep::Vias),
            "pads" => keeps.push(Keep::Pads),
            "copperpour" => keeps.push(Keep::Pours),
            other => notes.ignore(format!("zone.keepout.{other}")),
        }
    }
    if keeps.is_empty() {
        notes.ignore("zone");
        return Ok(None);
    }
    let layers = match (node.child("layers"), node.child("layer")) {
        (Some(ls), _) => many_layers(ls, notes),
        (None, Some(l)) => many_layers(l, notes),
        (None, None) => Vec::new(),
    };
    let polygon = node
        .child("polygon")
        .ok_or_else(|| unreadable(node.pos(), "a keepout without its (polygon …)"))?;
    Ok(Some(Keepout {
        polygon: points(polygon, notes)?,
        keeps,
        layers,
        // A KiCad keepout states no height (ryueda 16.E).
        max_height_nm: None,
    }))
}

/// `(model "path" (offset (xyz …)) (scale (xyz …)) (rotate (xyz …)))`.
/// KiCad's model frame is already y up (z out of the board), so its
/// numbers are kept as written.
fn model(node: &Sexpr, notes: &mut Notes) -> Result<ModelRef> {
    let xyz = |name: &str, factor: i64, default: i64, notes: &mut Notes| -> Result<[i64; 3]> {
        let Some(v) = node.child(name).and_then(|n| n.child("xyz")) else {
            return Ok([default; 3]);
        };
        let mut out = [0; 3];
        for (i, o) in out.iter_mut().enumerate() {
            let n = v
                .items()
                .get(i)
                .ok_or_else(|| unreadable(v.pos(), "(xyz x y z) has three numbers"))?;
            *o = notes.scaled(n, factor)?;
        }
        Ok(out)
    };
    for c in node.items().iter().skip(1) {
        match c.head() {
            Some("offset" | "scale" | "rotate") => {}
            Some("hide") if !yes(c) => {}
            Some(h) => notes.ignore(format!("model.{h}")),
            None => {}
        }
    }
    Ok(ModelRef {
        path: node.arg(0, "the model's path")?.to_owned(),
        offset_nm: xyz("offset", 1_000_000, 0, notes)?,
        rotation_mdeg: xyz("rotate", 1_000, 0, notes)?,
        scale_ppm: xyz("scale", 1_000_000, 1_000_000, notes)?,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn kicad_10s_jumpered_pads_are_read() {
        let text = r#"(footprint "SJ" (version 20260206)
  (layer "F.Cu")
  (jumper_pad_groups ("1" "2") ("2" "9"))
  (duplicate_pad_numbers_are_jumpers yes)
  (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu"))
  (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu"))
  (pad "3" smd rect (at 0 2) (size 1 1) (layers "F.Cu"))
  (pad "3" smd rect (at 0 4) (size 1 1) (layers "F.Cu")))"#;
        let mut notes = Notes::default();
        let r = read(text, &mut notes).unwrap();
        assert_eq!(
            r.footprint.jumpers,
            vec![vec!["1".to_owned(), "2".to_owned()], vec!["3".to_owned()]]
        );
        // A group naming a pad the footprint lacks: said, the rest kept
        // only while two pads remain.
        assert_eq!(
            notes.ignored.iter().map(String::as_str).collect::<Vec<_>>(),
            ["jumper_pad_groups.9"]
        );
        assert_eq!(notes.newer, None);
        // "no": only the explicit group.
        let mut notes = Notes::default();
        let off = read(
            &text.replace(
                "(duplicate_pad_numbers_are_jumpers yes)",
                "(duplicate_pad_numbers_are_jumpers no)",
            ),
            &mut notes,
        )
        .unwrap();
        assert_eq!(
            off.footprint.jumpers,
            vec![vec!["1".to_owned(), "2".to_owned()]]
        );
        assert_eq!(
            off.footprint
                .check()
                .iter()
                .filter(|f| f.is_error())
                .count(),
            0
        );
    }

    /// A footprint of our own, written as KiCad 6 writes them: every pad
    /// kind and shape, a keepout, user text, and a model named the
    /// KiCad 6 way.
    pub const SIX: &str = r#"(footprint "Every_Pad" (version 20211014) (generator pcbnew) (layer "F.Cu")
  (tedit 0) (descr "every pad") (tags "test pads")
  (attr smd exclude_from_bom)
  (solder_mask_margin 0.05) (clearance 0.2)
  (fp_text reference "REF**" (at 0 -3 0) (layer "F.SilkS") (effects (font (size 1 1.2) (thickness 0.15))))
  (fp_text value "Every_Pad" (at 0 3 90) (layer "F.Fab") hide (effects (font (size 1 1) (thickness 0.15))))
  (fp_text user "${REFERENCE}" (at 0 0) (layer "F.Fab") (effects (font (size 0.5 0.5) (thickness 0.08))))
  (fp_line (start -1 -2) (end 1 -2) (layer "F.SilkS") (width 0.12))
  (fp_rect (start -2.5 -2.5) (end 2.5 2.5) (layer "F.CrtYd") (width 0.05) (fill none))
  (fp_circle (center 0 0) (end 0.3 0.4) (layer "F.Fab") (width 0.1) (fill solid))
  (fp_arc (start -1 0) (mid 0 -1) (end 1 0) (layer "F.Fab") (width 0.1))
  (fp_poly (pts (xy 0 0) (xy 1 0) (xy 1 1)) (layer "Edge.Cuts") (width 0))
  (fp_line (start 0 0) (end 1 1) (layer "Rescue") (width 0.1))
  (pad "1" smd roundrect (at -1.5 0.5 90) (size 0.6 0.8) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.25) (solder_paste_margin_ratio -0.1))
  (pad "2" thru_hole oval (at 1.5 0.5) (size 1.2 2) (drill oval 0.6 1.2 (offset 0 0.1)) (layers *.Cu *.Mask) (zone_connect 2) (thermal_width 0.3) (thermal_gap 0.4))
  (pad "" np_thru_hole circle (at 0 0) (size 1 1) (drill 1) (layers *.Cu *.Mask))
  (pad "3" smd trapezoid (at 0 -1.5) (size 1 1) (rect_delta 0.2 0.1) (layers "F.Cu"))
  (pad "4" smd rect (at 0 1.5) (size 1 1) (chamfer_ratio 0.2) (chamfer top_left bottom_right) (layers "F.Cu") (die_length 0.5) (pinfunction "X"))
  (pad "5" smd custom (at 2 2) (size 0.5 0.5) (layers "F.Cu") (options (clearance outline) (anchor circle))
    (primitives (gr_poly (pts (xy 0 0) (xy 1 0) (xy 0 1)) (width 0) (fill yes))))
  (pad "6" connect circle (at 0 2.5) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (property pad_prop_testpoint))
  (zone (net 0) (net_name "") (layers F&B.Cu) (hatch edge 0.5) (keepout (tracks not_allowed) (vias allowed) (pads not_allowed) (copperpour not_allowed) (footprints allowed))
    (polygon (pts (xy -1 -1) (xy 1 -1) (xy 1 1))))
  (model "${KICAD6_3DMODEL_DIR}/Test.3dshapes/Every_Pad.wrl" (offset (xyz 0 0 0.1)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 -90)))
)
"#;

    /// KiCad 9's padstack and unused layers on a pad (ryueda 22.B).
    #[test]
    fn a_pads_padstack_and_unused_layers_are_read_not_ignored() {
        let text = r#"(footprint "x" (version 20241229) (layer "F.Cu")
          (pad "1" thru_hole circle (at 0 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask")
            (remove_unused_layers yes) (keep_end_layers yes) (zone_layer_connections "In1.Cu")
            (padstack (mode front_inner_back)
              (layer "Inner" (shape circle) (size 1.2 1.2))
              (layer "B.Cu" (shape rect) (size 1.7 1.7))))
          (pad "2" thru_hole circle (at 3 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask")
            (remove_unused_layers yes)
            (padstack (mode custom) (layer "In2.Cu" (shape circle) (size 1.0 1.0)))))"#;
        let mut notes = Notes::default();
        let f = read(text, &mut notes).unwrap().footprint;
        let pad = |n: &str| {
            f.pads
                .values()
                .find(|p| p.number.as_deref() == Some(n))
                .unwrap()
        };
        let p1 = pad("1");
        assert_eq!(p1.unused, Unused::RemoveKeepEnds);
        let s = p1.stack.as_ref().unwrap();
        assert_eq!(s.inner.as_ref().unwrap().size, [1_200_000, 1_200_000]);
        assert_eq!(s.bottom.as_ref().unwrap().shape, PadShape::Rect);
        let p2 = pad("2");
        assert_eq!(p2.unused, Unused::Remove);
        assert_eq!(
            p2.stack.as_ref().unwrap().layers[&CopperLayer::Inner(2)].size,
            [1_000_000, 1_000_000]
        );
        assert!(
            !notes.ignored.iter().any(|i| i.starts_with("pad.padstack")
                || i.starts_with("pad.remove_unused_layers")
                || i.starts_with("pad.keep_end_layers")
                || i.starts_with("pad.zone_layer_connections")),
            "{:?}",
            notes.ignored
        );
    }

    #[test]
    fn net_tie_pad_groups_are_read_as_a_bridged_jumpers_groups() {
        // ryueda 16.E.
        let mut notes = Notes::default();
        let r = read(
            r#"(footprint "SolderJumper-2_P1.3mm_Bridged_RoundedPad1.0x1.5mm" (net_tie_pad_groups "1,2" "3, 9")
            (pad "1" smd roundrect (at -0.65 0) (size 1 1.5) (layers "F.Cu"))
            (pad "2" smd roundrect (at 0.65 0) (size 1 1.5) (layers "F.Cu"))
            (pad "3" smd roundrect (at 1.65 0) (size 1 1.5) (layers "F.Cu")))"#,
            &mut notes,
        )
        .unwrap();
        let f = &r.footprint;
        assert_eq!(f.net_ties, vec![vec!["1".to_owned(), "2".to_owned()]]);
        assert!(
            f.jumpers.is_empty(),
            "a net tie isn't 22.C's same-net jumper group"
        );
        assert!(
            !notes.ignored.iter().any(|x| x == "net_tie_pad_groups"),
            "{:?}",
            notes.ignored
        );
        assert!(
            notes.ignored.iter().any(|x| x == "net_tie_pad_groups.9"),
            "{:?}",
            notes.ignored
        );
        assert_eq!(crate::footprint::format_of(f), 5);
        assert!(
            f.check()
                .iter()
                .all(|x| x.error.code != Code::InvalidDocument)
        );
    }

    /// ryueda 16.G: a board's copy of a `TestPoint` library footprint is
    /// a test point; another library's isn't.
    #[test]
    fn a_testpoint_librarys_footprint_on_a_board_is_flagged() {
        let text = |lib: &str| {
            format!(
                r#"(footprint "{lib}:TestPoint_Pad_D1.0mm" (layer "F.Cu")
  (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask")))"#
            )
        };
        let flags = |lib: &str| {
            let node = sexpr::parse(&text(lib)).unwrap();
            read_node(&node, &mut Notes::default(), true)
                .unwrap()
                .footprint
                .flags
        };
        assert_eq!(flags("TestPoint"), [Flag::Testpoint]);
        assert!(flags("Connector").is_empty());
    }

    /// #2075: a pad with `pad_prop_testpoint` is a test point by its own
    /// property; the footprint's other pads aren't, so it isn't flagged.
    #[test]
    fn a_testpoint_pad_does_not_flag_its_footprint() {
        let text = |name: &str| {
            format!(
                r#"(footprint "{name}" (layer "F.Cu")
  (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (property pad_prop_testpoint))
  (pad "2" smd circle (at 2 0) (size 1 1) (layers "F.Cu" "F.Mask")))"#
            )
        };
        let read = |name: &str| {
            let node = sexpr::parse(&text(name)).unwrap();
            let f = read_node(&node, &mut Notes::default(), true)
                .unwrap()
                .footprint;
            let pads: Vec<_> = f.pads.values().map(|p| p.property).collect();
            (f.flags, pads)
        };
        let pads = vec![Some(PadProperty::Testpoint), None];
        assert_eq!(read("Connector:Two"), (vec![], pads.clone()));
        assert_eq!(read("TestPoint:Two"), (vec![Flag::Testpoint], pads));
    }

    #[test]
    fn a_kicad_6_footprint_reads_with_y_up() {
        let mut notes = Notes::default();
        let r = read(SIX, &mut notes).unwrap();
        let f = &r.footprint;
        assert_eq!((f.name.as_str(), f.mount), ("Every_Pad", Mount::Smd));
        assert_eq!(f.tags, ["test", "pads"]);
        // Its `p7` alone is a test point (#2075).
        assert_eq!(f.flags, [Flag::ExcludeFromBom]);
        assert_eq!(f.margins.mask_margin_nm, Some(50_000));
        let reference = f.fields.reference.as_ref().unwrap();
        assert_eq!(
            (reference.at, reference.size_nm),
            ([0, 3_000_000], [872_727, 1_000_000])
        );
        let value = f.fields.value.as_ref().unwrap();
        assert!(value.hidden && value.rotation_mdeg == 90_000);
        let p = |id: &str| &f.pads[&Id::parse(id, "p").unwrap()];
        assert_eq!(p("p1").at, [-1_500_000, -500_000]);
        assert_eq!(p("p1").rotation_mdeg, 90_000);
        assert_eq!(p("p1").shape, PadShape::Roundrect { ratio_ppm: 250_000 });
        assert_eq!(p("p1").margins.paste_ratio_ppm, Some(-100_000));
        assert_eq!(p("p1").layers, ["copper.top", "paste.top", "mask.top"]);
        assert_eq!(
            p("p2").drill,
            Some(Drill::Slot {
                size: [600_000, 1_200_000],
                offset: [0, -100_000]
            })
        );
        assert_eq!(p("p2").layers, ["copper.all", "mask.top", "mask.bottom"]);
        assert_eq!(
            p("p2").thermal,
            Some(Thermal {
                spoke_nm: 300_000,
                gap_nm: 400_000,
                angle_mdeg: None
            })
        );
        assert_eq!(p("p2").margins.zone_connect, Some(ZoneConnect::Solid));
        assert_eq!(
            (p("p3").number.as_deref(), p("p3").kind),
            (None, PadKind::Npth)
        );
        assert_eq!(
            p("p4").shape,
            PadShape::Trapezoid {
                delta: [200_000, -100_000]
            }
        );
        assert_eq!(
            p("p5").shape,
            PadShape::Chamfered {
                ratio_ppm: 200_000,
                corners: vec![Corner::TopLeft, Corner::BottomRight],
                round_ratio_ppm: 0
            }
        );
        assert_eq!(p("p5").die_length_nm, Some(500_000));
        let PadShape::Custom { anchor, primitives } = &p("p6").shape else {
            panic!("custom")
        };
        assert_eq!(*anchor, Anchor::Circle);
        assert!(
            matches!(&primitives[0], Shape::Polygon { points, fill: true, .. } if points[2] == [0, -1_000_000])
        );
        assert_eq!(
            (p("p7").kind, p("p7").property),
            (PadKind::Connector, Some(PadProperty::Testpoint))
        );
        let g = |id: &str| &f.graphics[&Id::parse(id, "g").unwrap()];
        assert!(matches!(&g("g1").shape, Shape::Text { text, .. } if text == "${REFERENCE}"));
        assert_eq!(
            g("g2").shape,
            Shape::Line {
                start: [-1_000_000, 2_000_000],
                end: [1_000_000, 2_000_000],
                width_nm: 120_000
            }
        );
        assert_eq!(g("g3").layer, "courtyard.top");
        assert!(matches!(
            g("g4").shape,
            Shape::Circle {
                radius_nm: 500_000,
                fill: true,
                ..
            }
        ));
        assert!(matches!(
            g("g5").shape,
            Shape::Arc {
                mid: [0, 1_000_000],
                ..
            }
        ));
        assert_eq!(g("g6").layer, "edge");
        assert_eq!(f.graphics.len(), 6);
        let k = &f.keepouts[&Id::parse("k1", "k").unwrap()];
        assert_eq!(k.keeps, [Keep::Tracks, Keep::Pads, Keep::Pours]);
        assert_eq!(k.layers, ["copper.top", "copper.bottom"]);
        assert_eq!(
            r.models,
            [ModelRef {
                path: "${KICAD6_3DMODEL_DIR}/Test.3dshapes/Every_Pad.wrl".into(),
                offset_nm: [0, 0, 100_000],
                rotation_mdeg: [0, 0, -90_000],
                scale_ppm: [1_000_000; 3],
            }]
        );
        assert_eq!(notes.unmapped.iter().collect::<Vec<_>>(), ["Rescue"]);
        assert_eq!(
            notes.ignored.iter().collect::<Vec<_>>(),
            ["pad.pinfunction"]
        );
        assert!(notes.rounded.is_empty());
        let faults: Vec<Code> = f.check().iter().map(|x| x.error.code).collect();
        assert!(faults.is_empty(), "{faults:?}");
    }

    #[test]
    fn what_a_footprint_cant_hold_is_refused() {
        let mut n = Notes::default();
        let module = "(module \"x\" (layer F.Cu))";
        assert_eq!(
            read(module, &mut n).unwrap_err().code,
            Code::KicadLegacyUnsupported
        );
        let back = "(footprint \"x\" (layer \"B.Cu\"))";
        assert_eq!(read(back, &mut n).unwrap_err().code, Code::KicadUnreadable);
        let arc = "(footprint \"x\" (layer \"F.Cu\") (fp_poly (pts (xy 0 0) (arc (start 0 0) (mid 1 1) (end 2 0))) (layer \"F.SilkS\")))";
        assert_eq!(read(arc, &mut n).unwrap_err().code, Code::KicadUnreadable);
        let odd = "(footprint \"x\" (layer \"F.Cu\") (fp_circle (center 0 0) (end 1 1) (layer \"F.Fab\") (width 0)))";
        let mut n = Notes::default();
        let r = read(odd, &mut n).unwrap();
        let g = r.footprint.graphics.values().next().unwrap();
        assert!(matches!(
            g.shape,
            Shape::Circle {
                radius_nm: 1_414_214,
                ..
            }
        ));
        assert_eq!(n.rounded.len(), 1);
    }
}
