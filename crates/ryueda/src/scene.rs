//! A sheet as a window draws it (design 519, plan 3.B): `ryusch::paint`'s
//! items, each with its owner's index; the owners by reference path, each
//! with its kind, box and a hash of its items; the paper with its border
//! and title block; the sheet's pins and lint findings. Written as JSON
//! text, never a `Value` tree, so a 500-part sheet answers without one.

use crate::design::BlockFiles;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::project::Project;
use crate::schem::{self, Laid};
use ryusch::font::{Anchor, Font, Weight};
use ryusch::geom::{Nm, Point, Rect};
use ryusch::paint::{Item, Painted};
use ryusch::style::Rgb;
use ryusch::style::Theme;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

fn moved(at: Point, by: Point) -> Point {
    [at[0] + by[0], at[1] + by[1]]
}

fn point(at: Point, by: Point) -> String {
    serde_json::to_string(&moved(at, by)).expect("integers")
}

fn points(list: &[Point], by: Point) -> String {
    let list: Vec<Point> = list.iter().map(|p| moved(*p, by)).collect();
    serde_json::to_string(&list).expect("integers")
}

/// A box as `[[x0, y0], [x1, y1]]`.
pub fn rect_text(r: Rect, by: Point) -> String {
    format!("[{},{}]", point(r.min, by), point(r.max, by))
}

fn colour(c: Option<Rgb>) -> String {
    c.map_or_else(|| "null".to_owned(), |c| format!("\"{}\"", c.hex()))
}

fn anchor(a: Anchor) -> &'static str {
    match a {
        Anchor::Start => "start",
        Anchor::Middle => "middle",
        Anchor::End => "end",
    }
}

fn font(size: Nm, bold: bool) -> Font {
    let weight = if bold {
        Weight::SemiBold
    } else {
        Weight::Regular
    };
    Font { size, weight }
}

/// One item as a JSON object, moved by `by`, without its owner: a
/// `type` and what SVG draws it from; a text's `width` is the one SVG
/// stretches it to (`textLength`).
pub fn item_body(it: &Item, by: Point) -> String {
    match it {
        Item::Polyline {
            points: p,
            stroke,
            fill,
            width,
            dash,
        } => format!(
            r#"{{"type":"polyline","points":{},"stroke":"{}","fill":{},"width":{width},"dash":{dash}}}"#,
            points(p, by),
            stroke.hex(),
            colour(*fill)
        ),
        Item::Circle {
            center,
            radius,
            stroke,
            fill,
            width,
        } => format!(
            r#"{{"type":"circle","center":{},"radius":{radius},"stroke":{},"fill":{},"width":{width}}}"#,
            point(*center, by),
            colour(*stroke),
            colour(*fill)
        ),
        Item::Arc {
            start,
            mid,
            end,
            stroke,
            width,
        } => format!(
            r#"{{"type":"arc","start":{},"mid":{},"end":{},"stroke":"{}","width":{width}}}"#,
            point(*start, by),
            point(*mid, by),
            point(*end, by),
            stroke.hex()
        ),
        Item::Bezier {
            points: p,
            stroke,
            width,
        } => format!(
            r#"{{"type":"bezier","points":{},"stroke":"{}","width":{width}}}"#,
            points(p, by),
            stroke.hex()
        ),
        Item::Frame {
            rect,
            title_tab,
            stroke,
            paper,
            width,
            frame,
        } => format!(
            r#"{{"type":"frame","rect":{},"title_tab":{},"stroke":"{}","paper":"{}","width":{width},"frame":{frame}}}"#,
            rect_text(*rect, by),
            title_tab.map_or_else(|| "null".to_owned(), |t| rect_text(t, by)),
            stroke.hex(),
            paper.hex()
        ),
        Item::Bus {
            points: p,
            stroke,
            width,
        } => format!(
            r#"{{"type":"bus","points":{},"stroke":"{}","width":{width}}}"#,
            points(p, by),
            stroke.hex()
        ),
        Item::Text {
            text,
            at,
            size,
            anchor: a,
            vertical,
            colour: c,
            bold,
        } => format!(
            r#"{{"type":"text","text":{},"at":{},"size":{size},"anchor":"{}","vertical":{vertical},"colour":"{}","bold":{bold},"width":{}}}"#,
            serde_json::to_string(text).expect("a string"),
            point(*at, by),
            anchor(*a),
            c.hex(),
            ryusch::font::width_in(text, font(*size, *bold)).max(1)
        ),
        Item::Image { rect, png } => format!(
            r#"{{"type":"image","rect":[[{},{}],[{},{}]],"png":"{}"}}"#,
            rect.min[0],
            rect.min[1],
            rect.max[0],
            rect.max[1],
            ryusch::svg::base64(png)
        ),
        Item::Begin(l) => format!(r#"{{"type":"begin","layer":"{}"}}"#, l.key()),
        Item::End => r#"{"type":"end"}"#.to_owned(),
    }
}

/// `r` turned a quarter counterclockwise about `at` (text reading
/// upwards).
fn turned(r: Rect, at: Point) -> Rect {
    let t = |q: Point| [at[0] - (q[1] - at[1]), at[1] + (q[0] - at[0])];
    Rect::new(t(r.min), t(r.max))
}

/// The box of the circle through `a`, `b` and `c` (an arc's), rounded
/// outwards, or `None` when they are on a line. IEEE arithmetic and a
/// square root only: the same on every platform.
fn arc_circle_box(a: Point, b: Point, c: Point) -> Option<Rect> {
    let f = |p: Point| [p[0] as f64, p[1] as f64];
    let (a, b, c) = (f(a), f(b), f(c));
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d == 0.0 {
        return None;
    }
    let sq = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
    let ux = (sq(a) * (b[1] - c[1]) + sq(b) * (c[1] - a[1]) + sq(c) * (a[1] - b[1])) / d;
    let uy = (sq(a) * (c[0] - b[0]) + sq(b) * (a[0] - c[0]) + sq(c) * (b[0] - a[0])) / d;
    let r = ((a[0] - ux) * (a[0] - ux) + (a[1] - uy) * (a[1] - uy)).sqrt();
    Some(Rect::new(
        [(ux - r).floor() as Nm, (uy - r).floor() as Nm],
        [(ux + r).ceil() as Nm, (uy + r).ceil() as Nm],
    ))
}

/// What an item covers, half its pen round its lines: a text's box as
/// SVG lays it out, an arc's whole circle's (a little more than the arc,
/// never less), none for a layer's bounds.
pub fn item_box(it: &Item) -> Option<Rect> {
    let half = |w: Nm| w / 2 + 1;
    match it {
        Item::Polyline { points, width, .. } | Item::Bus { points, width, .. } => {
            Rect::of(points.iter().copied()).map(|r| r.grow(half(*width)))
        }
        Item::Circle {
            center,
            radius,
            width,
            ..
        } => Some(Rect::new(*center, *center).grow(radius + half(*width))),
        Item::Arc {
            start,
            mid,
            end,
            width,
            ..
        } => arc_circle_box(*start, *mid, *end)
            .or_else(|| Rect::of([*start, *mid, *end]))
            .map(|r| r.grow(half(*width))),
        Item::Bezier { points, width, .. } => {
            Rect::of(points.iter().copied()).map(|r| r.grow(half(*width)))
        }
        Item::Frame {
            rect,
            title_tab,
            width,
            ..
        } => Some(
            title_tab
                .map_or(*rect, |t| rect.union(t))
                .grow(half(*width)),
        ),
        Item::Text {
            text,
            at,
            size,
            anchor,
            vertical,
            bold,
            ..
        } => {
            let r = ryusch::font::text_box_in(text, font(*size, *bold), *at, *anchor);
            Some(if *vertical { turned(r, *at) } else { r })
        }
        Item::Image { rect, .. } => Some(*rect),
        Item::Begin(_) | Item::End => None,
    }
}

/// What layout key `key` draws: a part's key in `parts` is a component;
/// a key without a prefix that isn't a part's is a net's.
fn kind_of(key: &str, parts: &BTreeSet<&str>) -> &'static str {
    match key.split_once(':') {
        Some(("instance", _)) => "instance",
        Some(("port", _)) => "port",
        Some(("rail", _)) => "rail",
        Some(("bus", _)) => "bus",
        Some(("harness", _)) => "harness",
        Some(("region", _)) => "region",
        Some(("note", _)) => "note",
        Some(("label", _)) => "label",
        _ if parts.contains(key) => "component",
        _ => "net",
    }
}

/// One owner as it is built.
struct Owner {
    reference: String,
    kind: &'static str,
    net: Option<String>,
    /// What people call it (#1218): a port's, label's, rail's or net's
    /// name.
    name: Option<String>,
    boxed: Option<Rect>,
    hash: blake3::Hasher,
    /// Its compare mark (plan 13.A): of its keys' marks, added over
    /// changed over moved.
    mark: Option<&'static str>,
    /// A harness's leaves (plan 18.C), in its type's order.
    members: Vec<String>,
    /// The leaves a harness's line or connector carries.
    carries: Vec<String>,
    /// The part keys (`u2:1`) of a component of several units drawn here:
    /// what a drag moves, the component's other sheets left alone (ryueda
    /// 25.D).
    units: BTreeSet<String>,
}

/// A harness owner's members and carries by layout key (plan 18.C).
pub type HarnessLists<'a> = dyn Fn(&str) -> (Vec<String>, Vec<String>) + 'a;

/// `,"<name>":[…]`, or nothing for an empty list.
fn list_field(name: &str, list: &[String]) -> String {
    if list.is_empty() {
        return String::new();
    }
    format!(
        r#","{name}":{}"#,
        serde_json::to_string(list).expect("strings")
    )
}

fn mark_word(m: &ryusch::paint::Mark) -> &'static str {
    match m {
        ryusch::paint::Mark::Added => "added",
        ryusch::paint::Mark::Changed => "changed",
        ryusch::paint::Mark::Moved { .. } => "moved",
    }
}

/// Of an owner's mark so far and another of its keys', the stronger:
/// added over changed over moved.
fn stronger(a: Option<&'static str>, b: &'static str) -> &'static str {
    let rank = |w: &str| match w {
        "added" => 0,
        "changed" => 1,
        _ => 2,
    };
    match a {
        Some(a) if rank(a) <= rank(b) => a,
        _ => b,
    }
}

/// A sheet's items and owners as JSON text: `items` (an array, each
/// `{"owner": n or null, …item}`) and `owners` (an array of `{ref, kind,
/// net, name?, box, hash}`), and each owner's index by its reference path.
pub struct Owned {
    pub items: String,
    pub owners: String,
    pub index: BTreeMap<String, usize>,
}

/// [`Owned`] for block `block`'s painted sheet: first `under` (the
/// paper's border and title block, drawn under everything, owned by no
/// one) moved by `shift` into the sheet's frame, then `painted`'s items
/// with their owners by reference path (`schem::ref_path`). `parts` are
/// the components' part keys. An owner's hash is BLAKE3 over its items'
/// JSON without their owner index, so no other owner moves it. With a
/// compare's `marks` (by layout key), an owner carries its `mark`; an
/// owner whose reference is in `unsettled` (a component mid-merge, drawn
/// at the value its file holds: #1103) carries `"unsettled": true`.
/// `names` gives the name people read for a layout key (a net's ID,
/// `port:<id>`, `rail:<id>`), #1218; `harnesses` a harness's line's or
/// connector's members and the leaves it carries (plan 18.C), written only
/// where not empty, so other owners' bytes hold; so too the units drawn of
/// a component of several.
#[allow(clippy::too_many_arguments)]
pub fn owned(
    block: &Id,
    under: &[Item],
    shift: Point,
    painted: &Painted,
    parts: &BTreeSet<&str>,
    marks: Option<&BTreeMap<String, ryusch::paint::Mark>>,
    unsettled: &BTreeSet<String>,
    names: &dyn Fn(&str) -> Option<String>,
    harnesses: &HarnessLists,
) -> Owned {
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut owners: Vec<Owner> = Vec::new();
    let mut items = String::from("[");
    let mut first = true;
    let mut put = |items: &mut String, owner: Option<usize>, body: &str| {
        if !first {
            items.push(',');
        }
        first = false;
        let owner = owner.map_or_else(|| "null".to_owned(), |i| i.to_string());
        let _ = write!(items, r#"{{"owner":{owner},{}"#, &body[1..]);
    };
    for it in under {
        put(&mut items, None, &item_body(it, shift));
    }
    for (it, key) in painted.items.iter().zip(&painted.owners) {
        let body = item_body(it, [0, 0]);
        let owner = match key {
            None => None,
            Some(key) => {
                let r = crate::schem::ref_path(block, key);
                let i = match index.get(&r) {
                    Some(i) => *i,
                    None => {
                        let net_key = key
                            .strip_prefix("label:")
                            .and_then(|rest| rest.rsplit_once('@'))
                            .map(|(net, _)| net);
                        let net = net_key.map(|n| crate::schem::ref_path(block, n));
                        let kind = kind_of(key, parts);
                        let name = match kind {
                            "label" => net_key.and_then(names),
                            "port" | "rail" | "net" | "harness" => names(key),
                            _ => None,
                        };
                        let (members, carries) = if kind == "harness" {
                            harnesses(key)
                        } else {
                            (Vec::new(), Vec::new())
                        };
                        owners.push(Owner {
                            members,
                            carries,
                            units: BTreeSet::new(),
                            reference: r.clone(),
                            kind,
                            net,
                            name,
                            boxed: None,
                            hash: blake3::Hasher::new(),
                            mark: None,
                        });
                        index.insert(r, owners.len() - 1);
                        owners.len() - 1
                    }
                };
                let o = &mut owners[i];
                if o.kind == "component" && key.contains(':') && !o.units.contains(key) {
                    o.units.insert(key.clone());
                }
                if let Some(m) = marks.and_then(|m| m.get(key)) {
                    o.mark = Some(stronger(o.mark, mark_word(m)));
                }
                o.hash.update(body.as_bytes());
                o.hash.update(b"\n");
                if let Some(b) = item_box(it) {
                    o.boxed = Some(o.boxed.map_or(b, |x| x.union(b)));
                }
                Some(i)
            }
        };
        put(&mut items, owner, &body);
    }
    items.push(']');
    let list: Vec<String> = owners
        .iter()
        .map(|o| {
            format!(
                r#"{{"ref":{},"kind":"{}","net":{}{},"box":{},"hash":"{}"{}{}{}{}{}}}"#,
                serde_json::to_string(&o.reference).expect("a string"),
                o.kind,
                o.net.as_ref().map_or_else(
                    || "null".to_owned(),
                    |n| serde_json::to_string(n).expect("a string")
                ),
                o.name.as_ref().map_or_else(String::new, |n| format!(
                    r#","name":{}"#,
                    serde_json::to_string(n).expect("a string")
                )),
                o.boxed
                    .map_or_else(|| "null".to_owned(), |b| rect_text(b, [0, 0])),
                &o.hash.finalize().to_hex()[..32],
                o.mark
                    .map_or_else(String::new, |m| format!(r#","mark":"{m}""#)),
                if unsettled.contains(&o.reference) {
                    r#","unsettled":true"#
                } else {
                    ""
                },
                list_field("members", &o.members),
                list_field("carries", &o.carries),
                list_field("units", &o.units.iter().cloned().collect::<Vec<_>>()),
            )
        })
        .collect();
    Owned {
        items,
        owners: format!("[{}]", list.join(",")),
        index,
    }
}

/// A sheet's page as the PDF pages it (plans 2.E and 18.A): its paper,
/// where the sheet's frame sits on it, and what the paper draws there
/// (the border, zones and title block) in the paper's frame, in `look`:
/// its page among the design's from the committed layouts, so the first
/// draws the first block.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sheet_paper(
    p: &Project,
    b: &crate::design::BlockFiles,
    laid: &Laid,
    shown: Option<&schem::Layer>,
    sid: &str,
    look: &ryusch::style::Look,
    dates: &crate::title_block::Dates,
) -> ([Nm; 2], [Nm; 2], Vec<Item>) {
    let layout = &laid.outcome.layout;
    let sheets = sheets_of(layout);
    let place = sheets.iter().position(|(k, _)| k == sid).unwrap_or(0);
    let name = sheets.get(place).map_or("", |s| s.1.as_str());
    let band = schem::band(p);
    let area = laid.built.input.area_in(layout, sid);
    let paper = [
        area[0] + 2 * schem::BORDER,
        area[1] + 2 * schem::BORDER + band,
    ];
    let origin = [schem::BORDER, schem::BORDER + band];
    let design_name = shown
        .and_then(|l| {
            p.conn
                .designs
                .get(&l.design)
                .and_then(|d| d.item.as_ref().ok())
                .map(|d| d.name.clone())
                .or_else(|| Some(l.design.to_string()))
        })
        .unwrap_or_default();
    let resolved = crate::title_block::resolve(p);
    let (page, pages) = shown
        .and_then(|l| {
            let root = crate::netlist::design_root(p, &l.design).ok()?;
            let all = crate::output::stored_pages(p, &root);
            let i = all
                .iter()
                .position(|x| x.block == b.id && x.path == l.path && x.sheet == sid)?;
            Some((i + 1, all.len()))
        })
        .unwrap_or((place + 1, sheets.len()));
    let values = crate::output::title_values(
        p,
        &crate::cascade::Layers::of(p),
        b,
        &design_name,
        shown.map_or("", |l| l.stack_path.as_str()),
        name,
        sheets.len(),
        format!("{}/{}", place + 1, sheets.len()),
        page,
        pages,
        schem::paper_name(p, layout, sid),
        dates,
    );
    let under = crate::pdf::paper_items(
        paper,
        crate::title_block::under(paper, &resolved, page == 1, &values, look),
        look,
    );
    (paper, origin, under)
}

/// Every block design `design` places (#952, plan 18.A), root first,
/// each once: its name, its occurrences, whether it is laid out, and its
/// sheets (the first occurrence's) in canvas order, from the committed
/// layouts alone.
pub fn design_blocks(p: &Project, design: &Id) -> Option<Vec<Value>> {
    let root = crate::netlist::design_root(p, design).ok()?;
    let mut order: Vec<Id> = Vec::new();
    let mut by: BTreeMap<Id, (Vec<String>, Vec<Value>, bool)> = BTreeMap::new();
    for pg in crate::output::stored_pages(p, &root) {
        let e = by.entry(pg.block.clone()).or_insert_with(|| {
            order.push(pg.block.clone());
            (Vec::new(), Vec::new(), !pg.sheet.is_empty())
        });
        let path = pg.path.iter().map(Id::as_str).collect::<Vec<_>>().join("/");
        let first_layer = e.0.is_empty() || e.0.first() == Some(&path);
        if !e.0.contains(&path) {
            e.0.push(path);
        }
        if first_layer && !pg.sheet.is_empty() {
            let layout = p
                .conn
                .block(&pg.block)
                .ok()
                .and_then(|b| b.layout.as_ref())
                .and_then(|l| l.as_ref().ok());
            let paper = layout
                .map(|l| schem::paper_name(p, l, &pg.sheet))
                .unwrap_or_default();
            e.1.push(json!({"id": pg.sheet, "name": pg.name, "paper": paper}));
        }
    }
    Some(
        order
            .into_iter()
            .map(|id| {
                let (inst, sheets, laid) = &by[&id];
                let name = p
                    .conn
                    .block(&id)
                    .ok()
                    .and_then(|b| b.block.item.as_ref().ok())
                    .map(|b| b.name.clone())
                    .unwrap_or_default();
                json!({"block": id, "name": name, "instances": inst, "laid_out": laid, "sheets": sheets})
            })
            .collect(),
    )
}

/// What `scene` is asked: a design's root block unless `block`, its
/// first sheet in canvas order unless `sheet` (an ID or a name), a
/// layer's designators (an instance or stack path; the first), a theme.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    pub design: Option<String>,
    pub block: Option<String>,
    pub sheet: Option<String>,
    pub layer: Option<String>,
    pub theme: Theme,
    /// The dates the title block may read (plan 18.A), as the session
    /// finds them.
    pub dates: crate::title_block::Dates,
}

/// `sheet_not_found`: block `block` has no sheet `s`; its sheets listed.
pub fn sheet_not_found(block: &Id, s: &str, sheets: &[(String, String)]) -> Error {
    Error::new(
        Code::SheetNotFound,
        format!("block {block} has no sheet {s}"),
    )
    .with("block", block)
    .with("sheet", s)
    .with("sheets", sheet_list(sheets))
}

fn sheet_list(sheets: &[(String, String)]) -> Vec<Value> {
    sheets
        .iter()
        .map(|(k, n)| json!({"sheet": k, "name": n}))
        .collect()
}

/// A layout's sheets in canvas order, `(ID, name)`.
pub fn sheets_of(layout: &ryusch::layout::Layout) -> Vec<(String, String)> {
    ryusch::canvas::order(layout)
        .into_iter()
        .map(|k| {
            let name = layout.sheets[&k].name.clone();
            (k, name)
        })
        .collect()
}

/// The sheet `asked` names (an ID or a name), else the first.
pub fn sheet_named(block: &Id, sheets: &[(String, String)], asked: Option<&str>) -> Result<String> {
    match asked {
        Some(s) => sheets
            .iter()
            .find(|(k, n)| k == s || n == s)
            .map(|(k, _)| k.clone())
            .ok_or_else(|| sheet_not_found(block, s, sheets)),
        None => sheets
            .first()
            .map(|(k, _)| k.clone())
            .ok_or_else(|| sheet_not_found(block, "", sheets)),
    }
}

/// The blocks block `b`'s drawing reads: itself, those it places (their
/// symbols' ports and names) and those that place it along every layer
/// (their designator formats).
fn drawn_from(p: &Project, b: &BlockFiles) -> BTreeSet<String> {
    let mut out = BTreeSet::from([b.id.to_string()]);
    out.extend(
        b.instances
            .values()
            .filter_map(|i| i.item.as_ref().ok())
            .map(|i| i.of.to_string()),
    );
    for l in schem::layers(p, &b.id) {
        let Some(root) = p
            .conn
            .designs
            .get(&l.design)
            .and_then(|d| d.item.as_ref().ok())
            .map(|d| d.root.clone())
        else {
            continue;
        };
        let mut at = root;
        for iid in &l.path {
            out.insert(at.to_string());
            match p
                .conn
                .blocks
                .get(&at)
                .and_then(|x| x.instances.get(iid))
                .and_then(|i| i.item.as_ref().ok())
            {
                Some(i) => at = i.of.clone(),
                None => break,
            }
        }
    }
    out
}

/// The revisions block `b`'s scene is drawn from, as `project.changed`
/// names them: `project`, `style`, `standards`, every `lib/<alias>`, and
/// `block/<id>` and `layout/<id>` of each block [`drawn_from`] gives. A
/// window draws a sheet again only when one of these moves.
pub fn revisions(p: &Project, b: &BlockFiles) -> BTreeMap<String, Value> {
    let _s = crate::profile::stage("scene.revisions");
    let blocks = drawn_from(p, b);
    crate::server::revisions(p)
        .into_iter()
        .filter(|(k, _)| {
            matches!(k.as_str(), "project" | "style" | "standards")
                || k.starts_with("lib/")
                || k.strip_prefix("block/")
                    .or_else(|| k.strip_prefix("layout/"))
                    .is_some_and(|id| blocks.contains(id))
        })
        .collect()
}

/// One token for [`revisions`]: BLAKE3 of their canonical JSON, 32 hex.
pub fn revision(revs: &BTreeMap<String, Value>) -> String {
    let text = crate::canonical::to_string(&json!(revs));
    blake3::hash(text.as_bytes()).to_hex()[..32].to_owned()
}

/// A pin as the scene lists it.
#[derive(Serialize)]
struct Pin<'a> {
    #[serde(rename = "ref")]
    reference: String,
    owner: Option<usize>,
    at: Point,
    base: Point,
    number: &'a str,
    name: &'a str,
    /// The name without its overline markup, when it has some (plan
    /// 18.A).
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(rename = "type")]
    kind: &'static str,
    net: Option<String>,
    nc: bool,
}

fn pin_kind(k: ryusch::input::PinKind) -> &'static str {
    use ryusch::input::PinKind as K;
    match k {
        K::Input => "input",
        K::Output => "output",
        K::Bidirectional => "bidirectional",
        K::TriState => "tri_state",
        K::Passive => "passive",
        K::Free => "free",
        K::Unspecified => "unspecified",
        K::PowerIn => "power_in",
        K::PowerOut => "power_out",
        K::OpenCollector => "open_collector",
        K::OpenEmitter => "open_emitter",
        K::NoConnect => "no_connect",
    }
}

/// Every component pin on sheet `sid`: its reference path, where wires
/// meet it and where it meets the body, and its net's reference path.
fn pins<'a>(
    block: &Id,
    laid: &'a Laid,
    sid: &str,
    index: &BTreeMap<String, usize>,
) -> Vec<Pin<'a>> {
    let layout = &laid.outcome.layout;
    let input = &laid.built.input;
    let mut out = Vec::new();
    for (part, of) in input.parts.iter().zip(&laid.built.of) {
        let schem::Of::Unit { component, .. } = of else {
            continue;
        };
        let Some(x) = layout.placed.get(&part.key).filter(|x| x.sheet == sid) else {
            continue;
        };
        let shape =
            ryusch::shape::Shape::of(part, ryusch::geom::Place::new(x.at, x.rotation, x.mirror));
        let owner_ref = format!("{block}/{component}");
        let owner = index.get(&owner_ref).copied();
        for (pin, at) in part.pins.iter().zip(&shape.pins) {
            out.push(Pin {
                reference: format!("{owner_ref}/{}", pin.number),
                owner,
                at: at.end,
                base: at.base,
                number: &pin.number,
                name: &pin.name,
                text: ryusch::markup::has(&pin.name)
                    .then(|| ryusch::markup::plain(&pin.name).into_owned()),
                kind: pin_kind(pin.kind),
                net: pin
                    .net
                    .and_then(|n| input.nets.get(n))
                    .map(|n| schem::ref_path(block, &n.key)),
                nc: pin.nc,
            });
        }
    }
    out
}

/// A finding as the scene lists it: the sheet's lint, its references as
/// reference paths.
#[derive(Serialize)]
struct Finding<'a> {
    code: &'a str,
    /// `error`, `warning`, or a person's rule's `preference`.
    severity: &'static str,
    message: &'a str,
    refs: Vec<String>,
}

/// What the scene says besides its items and owners.
#[derive(Serialize)]
struct Head<'a> {
    schema: u64,
    block: &'a Id,
    design: Option<String>,
    layer: Option<Value>,
    layers: Vec<Value>,
    sheet: &'a str,
    name: &'a str,
    sheets: Vec<Value>,
    theme: Theme,
    revision: String,
    revisions: BTreeMap<String, Value>,
    paper: Value,
    score: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    invalid: Option<&'a Error>,
    findings: Vec<Finding<'a>>,
    pins: Vec<Pin<'a>>,
    /// With `compare` (plan 13.A): the revision and commit compared with,
    /// and the revision's block's error when it doesn't lay out.
    #[serde(skip_serializing_if = "Option::is_none")]
    against: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    counts: Option<ryusch::paint::Counts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    leaders: Option<Vec<Value>>,
    /// Every block the design places (#952), root first, depth first as
    /// `output` pages them: `block`, `name`, its occurrences' instance
    /// paths (`instances`), `laid_out`, and its `sheets` in canvas order
    /// (`id`, `name`, `paper`), from the committed layout files.
    #[serde(skip_serializing_if = "Option::is_none")]
    blocks: Option<Vec<Value>>,
}

/// What a compare scene is drawn against (plan 13.A): the revision as
/// asked, its commit, its project and its block laid out.
pub struct Against<'a> {
    pub rev: &'a str,
    pub commit: &'a str,
    pub then: &'a Project,
    pub laid: &'a Result<Option<Laid>>,
}

/// One sheet of a block as a window draws it (design 519), as JSON text:
/// laid out in memory exactly as `render` lays it out (nothing written),
/// a layer's designators, the sheet's look in `ask.theme`; `schema`
/// ([`crate::OUTPUT_SCHEMA`]), `items` (the
/// paper's border, zone marks and title block first, then the sheet's,
/// in the sheet's frame, nanometres, y up), `owners`, `pins`, the sheet's
/// lint `findings` and `score`, the `paper` (`size`, its `rect` in the
/// sheet's frame, `colour`, `canvas`), and the `revisions` it is drawn
/// from with their `revision`.
pub fn scene(p: &Project, ask: &Ask) -> Result<String> {
    scene_with(p, ask, None, None)
}

/// [`scene`], and with `against` the compare scene (plan 13.A): each
/// owner's `mark`, the revision's `ghosts` (each item as `items` are,
/// with its owner's `ref`, `kind` and `box`), moved parts' `leaders`,
/// the sheet's `counts`, each sheet's counts in `sheets` and the sheets
/// only the revision has (`removed`), and `against` (`rev`, `commit`,
/// `invalid` when the revision's block doesn't lay out), all decided by
/// `compare::marks` and `ryusch::paint::decide` as `render --compare`.
pub fn scene_with(
    p: &Project,
    ask: &Ask,
    against: Option<&Against>,
    revs: Option<BTreeMap<String, Value>>,
) -> Result<String> {
    let b = crate::schemcmd::blocks(p, ask.design.as_deref(), ask.block.as_deref())?[0];
    let stage = crate::profile::stage("scene.lay");
    let mut laid = schem::lay(p, b, None, &[], ryusch::input::Relayout::None)?;
    drop(stage);
    let stage = crate::profile::stage("scene.layer");
    let (layers, shown) = crate::schemcmd::show_layer(p, b, &mut laid, ask.layer.as_deref())?;
    drop(stage);
    let layout = &laid.outcome.layout;
    let sheets = sheets_of(layout);
    let sid = sheet_named(&b.id, &sheets, ask.sheet.as_deref())?;
    let place = sheets.iter().position(|(k, _)| *k == sid).unwrap_or(0);
    let name = sheets[place].1.as_str();
    let stage = crate::profile::stage("scene.looks");
    let looks = crate::schemcmd::looks(p, b, &laid.built, layout, ask.theme);
    drop(stage);
    let look = looks.get(&sid).cloned().unwrap_or_default();
    let stage = crate::profile::stage("scene.paint");
    let painted = ryusch::paint::sheet_in(&laid.built.input, layout, &sid, &look);
    drop(stage);
    let stage = crate::profile::stage("scene.compare");
    // The compare (plan 13.A): decided once, as `render --compare`
    // decides it.
    let compared = against.map(|a| {
        let then_laid = a.laid.as_ref().ok().and_then(Option::as_ref);
        let all = crate::compare::marks(p, &laid, a.then, then_laid, &b.id, a.rev);
        let here = all.get(&sid).cloned().unwrap_or_default();
        let then_block = a.then.conn.blocks.get(&b.id);
        let was = then_laid
            .zip(then_block)
            .filter(|(o, _)| o.outcome.layout.sheets.contains_key(&sid))
            .map(|(o, tb)| {
                let looks =
                    crate::schemcmd::looks(a.then, tb, &o.built, &o.outcome.layout, ask.theme);
                ryusch::paint::sheet_in(
                    &o.built.input,
                    &o.outcome.layout,
                    &sid,
                    &looks.get(&sid).cloned().unwrap_or_default(),
                )
            });
        let decided = ryusch::paint::decide(was.as_ref(), &here, &look);
        let then_parts: BTreeSet<String> = then_laid
            .map(|o| {
                o.built
                    .input
                    .parts
                    .iter()
                    .zip(&o.built.of)
                    .filter(|(_, of)| matches!(of, schem::Of::Unit { .. }))
                    .map(|(part, _)| part.key.clone())
                    .collect()
            })
            .unwrap_or_default();
        let removed: Vec<(String, String)> = then_laid
            .map(|o| sheets_of(&o.outcome.layout))
            .unwrap_or_default()
            .into_iter()
            .filter(|(k, _)| !layout.sheets.contains_key(k))
            .collect();
        Compared {
            against: a,
            all,
            here,
            decided,
            then_parts,
            removed,
        }
    });
    drop(stage);
    let parts: BTreeSet<&str> = laid
        .built
        .input
        .parts
        .iter()
        .zip(&laid.built.of)
        .filter(|(_, of)| matches!(of, schem::Of::Unit { .. }))
        .map(|(part, _)| part.key.as_str())
        .collect();
    // The paper as the PDF pages it, in the sheet's frame.
    let stage = crate::profile::stage("scene.paper");
    let (paper, origin, under) = sheet_paper(p, b, &laid, shown.as_ref(), &sid, &look, &ask.dates);
    let design = shown.as_ref().map(|l| l.design.to_string());
    // #1218: what a port, a rail or a net is called, by layout key.
    let names = |key: &str| -> Option<String> {
        if let Some(id) = key.strip_prefix("port:") {
            let blk = b.block.item.as_ref().ok()?;
            return blk.ports.get(id).map(|x| x.name.clone());
        }
        if let Some(id) = key.strip_prefix("rail:") {
            let r = p.conn.rails.get(id)?.item.as_ref().ok()?;
            return Some(format!("rail {}", r.name));
        }
        // A harness's line and connector: its name (plan 18.C).
        if let Some(h) = key.strip_prefix("harness:") {
            let id = h.strip_suffix("#1").unwrap_or(h);
            let blk = b.block.item.as_ref().ok()?;
            return blk.harnesses.get(id).map(|x| x.name.clone());
        }
        let n = b.nets.get(key)?.item.as_ref().ok()?;
        Some(n.name.clone())
    };
    // Plan 18.C: a harness line's members and carries (every leaf), a
    // connector's (the leaves its entries carry).
    let input = &laid.built.input;
    let harnesses = |key: &str| -> (Vec<String>, Vec<String>) {
        let (line, conn) = match key.strip_suffix("#1") {
            Some(line) => (line, Some(key)),
            None => (key, None),
        };
        let Some(h) = input.harnesses.iter().find(|h| h.key == line) else {
            return (Vec::new(), Vec::new());
        };
        let all: Vec<String> = h.leaves.iter().map(|(l, _)| l.clone()).collect();
        match conn.and_then(|c| input.part(c)) {
            Some(pi) => {
                let nets: BTreeSet<usize> =
                    input.parts[pi].pins.iter().filter_map(|x| x.net).collect();
                let carries = h
                    .leaves
                    .iter()
                    .filter(|(_, n)| nets.contains(n))
                    .map(|(l, _)| l.clone())
                    .collect();
                (Vec::new(), carries)
            }
            None => (all.clone(), all),
        }
    };
    drop(stage);
    let stage = crate::profile::stage("scene.owners");
    let owned = owned(
        &b.id,
        &under,
        [-origin[0], -origin[1]],
        &painted,
        &parts,
        compared.as_ref().map(|c| &c.here.marks),
        &b.unsettled
            .keys()
            .map(|id| schem::ref_path(&b.id, id.as_str()))
            .collect(),
        &names,
        &harnesses,
    );
    drop(stage);
    let stage = crate::profile::stage("scene.lint");
    // Only the sheet drawn: its findings and score are the whole lint's.
    let (found, lint_scores) = crate::schem::lint_sheet(&laid, &crate::lint::prefs(p), &sid);
    // The rules' findings on the sheet, and the scores with them.
    let personal = crate::rulelang::layers::personal();
    drop(stage);
    let stage = crate::profile::stage("scene.rules");
    let rules = crate::rulelang::block_findings(p, b, &laid, personal.as_ref());
    let scores = crate::rulelang::scored(lint_scores, &rules);
    drop(stage);
    let _json = crate::profile::stage("scene.json");
    // The caller's when it keyed its cache by them (#1892: computed once).
    let revs = revs.unwrap_or_else(|| revisions(p, b));
    let blocks = shown.as_ref().and_then(|l| design_blocks(p, &l.design));
    let head = Head {
        schema: crate::OUTPUT_SCHEMA,
        block: &b.id,
        design,
        layer: shown.as_ref().map(schem::Layer::to_json),
        layers: layers.iter().map(schem::Layer::to_json).collect(),
        sheet: &sid,
        name,
        sheets: match &compared {
            None => sheet_list(&sheets),
            Some(c) => sheets
                .iter()
                .map(|(k, n)| {
                    json!({
                        "sheet": k,
                        "name": n,
                        "counts": c.all.get(k).map(ryusch::paint::Marks::counts).unwrap_or_default(),
                    })
                })
                .chain(
                    c.removed
                        .iter()
                        .map(|(k, n)| json!({"sheet": k, "name": n, "removed": true})),
                )
                .collect(),
        },
        theme: ask.theme,
        revision: revision(&revs),
        revisions: revs,
        paper: json!({
            "size": paper,
            "rect": [[-origin[0], -origin[1]], [paper[0] - origin[0], paper[1] - origin[1]]],
            "colour": look.role(ryusch::style::Role::Paper).hex(),
            "canvas": look.role(ryusch::style::Role::Canvas).hex(),
            "diff": {
                "added": look.role(ryusch::style::Role::DiffAdded).hex(),
                "changed": look.role(ryusch::style::Role::DiffChanged).hex(),
                "removed": look.role(ryusch::style::Role::DiffRemoved).hex(),
            },
        }),
        score: scores.iter().find(|s| s.sheet == sid).map(|s| s.score),
        stale: laid.stale,
        invalid: laid.invalid.as_ref(),
        findings: found
            .iter()
            .filter(|f| f.sheet == sid)
            .map(|f| Finding {
                code: f.code,
                severity: f.severity.word(),
                message: &f.message,
                refs: f.refs.iter().map(|k| schem::ref_path(&b.id, k)).collect(),
            })
            .chain(rules.iter().filter(|f| f.sheet == sid).map(|f| Finding {
                code: &f.code,
                severity: f.severity.as_str(),
                message: &f.message,
                refs: f.refs.iter().map(|k| schem::ref_path(&b.id, k)).collect(),
            }))
            .collect(),
        pins: pins(&b.id, &laid, &sid, &owned.index),
        against: compared.as_ref().map(|c| {
            let mut v = json!({"rev": c.against.rev, "commit": c.against.commit});
            if let Err(e) = c.against.laid {
                v["invalid"] = json!(e);
            }
            v
        }),
        counts: compared.as_ref().map(|c| c.here.counts()),
        blocks,
        leaders: compared.as_ref().map(|c| {
            c.decided
                .leaders
                .iter()
                .filter_map(|(k, it)| match it {
                    Item::Polyline { points, .. } if points.len() == 2 => Some(json!({
                        "ref": schem::ref_path(&b.id, k),
                        "from": points[0],
                        "to": points[1],
                    })),
                    _ => None,
                })
                .collect()
        }),
    };
    // A compare's ghosts: each item as `items` are, with its owner's
    // reference, kind and box.
    let ghosts = compared.as_ref().map(|c| {
        let then_parts: BTreeSet<&str> = c.then_parts.iter().map(String::as_str).collect();
        let list: Vec<String> = c
            .decided
            .ghosts
            .iter()
            .map(|(it, k)| {
                let body = item_body(it, [0, 0]);
                format!(
                    r#"{{"ref":{},"kind":"{}","box":{},{}"#,
                    serde_json::to_string(&schem::ref_path(&b.id, k)).expect("a string"),
                    kind_of(k, &then_parts),
                    item_box(it).map_or_else(|| "null".to_owned(), |r| rect_text(r, [0, 0])),
                    &body[1..]
                )
            })
            .collect();
        format!("[{}]", list.join(","))
    });
    let mut text = serde_json::to_string(&head)
        .map_err(|e| Error::new(Code::Internal, format!("a scene's head: {e}")))?;
    text.pop();
    let _ = write!(
        text,
        r#","items":{},"owners":{}"#,
        owned.items, owned.owners
    );
    if let Some(g) = ghosts {
        let _ = write!(text, r#","ghosts":{g}"#);
    }
    text.push('}');
    Ok(text)
}

/// A compare as one scene draws it (plan 13.A).
struct Compared<'a> {
    against: &'a Against<'a>,
    /// Every working sheet's marks.
    all: BTreeMap<String, ryusch::paint::Marks>,
    /// This sheet's.
    here: ryusch::paint::Marks,
    decided: ryusch::paint::Decided,
    /// The revision's components' part keys.
    then_parts: BTreeSet<String>,
    /// The sheets only the revision has, `(ID, name)`.
    removed: Vec<(String, String)>,
}

/// `scene` as the session answers it: a scene drawn before from the same
/// revisions comes from the session's [`SCENES`](crate::session::SCENES),
/// else it is drawn and kept.
pub fn answer(session: &mut crate::session::Session, ask: &Ask) -> Result<crate::proto::Answer> {
    use ryu_session::rpc::Raw;
    let keying = crate::profile::stage("scene.key");
    let (key, revs) = {
        let p = session.project();
        let b = crate::schemcmd::blocks(p, ask.design.as_deref(), ask.block.as_deref())?[0];
        let revs = revisions(p, b);
        (format!("{ask:?}\u{0}{}", revision(&revs)), revs)
    };
    drop(keying);
    let text = match session.scene(&key) {
        Some(t) => t,
        None => {
            let t = std::sync::Arc::new(scene_with(session.project(), ask, None, Some(revs))?);
            session.keep_scene(key, t.clone());
            t
        }
    };
    Ok(crate::proto::Answer::raw(Raw::Result(
        text.as_ref().clone(),
    )))
}

/// `scene --rev` as the session answers it (plan 13.A): the sheet as
/// revision `commit`'s project `p` draws it, kept in the session's scenes
/// by the ask and the commit. The server adds `commit` to the answer.
pub fn answer_at(
    session: &mut crate::session::Session,
    p: &Project,
    commit: &str,
    ask: &Ask,
) -> Result<crate::proto::Answer> {
    use ryu_session::rpc::Raw;
    let key = format!("{ask:?}\u{0}@{commit}");
    let text = match session.scene(&key) {
        Some(t) => t,
        None => {
            let t = std::sync::Arc::new(scene(p, ask)?);
            session.keep_scene(key, t.clone());
            t
        }
    };
    Ok(crate::proto::Answer::raw(Raw::Result(
        text.as_ref().clone(),
    )))
}

/// `scene --compare` as the session answers it (plan 13.A): the working
/// sheet marked against `rev`, the revision's block laid out once
/// ([`Session::laid_at`](crate::session::Session::laid_at)), kept in the
/// session's scenes by the ask, the working revisions it is drawn from
/// and the revision's key, so `HEAD` moving after a commit is a new key.
pub fn answer_compare(
    session: &mut crate::session::Session,
    ask: &Ask,
    rev: &str,
) -> Result<crate::proto::Answer> {
    use ryu_session::rpc::Raw;
    if rev == "working" {
        return Err(Error::new(
            Code::InvalidParam,
            "a compare is against a Git revision: the working files are what it compares",
        )
        .with("param", "compare"));
    }
    let keying = crate::profile::stage("scene.compare.key");
    let (commit, key, then) = session.at_keyed(rev)?;
    let (block, layer, scene_key, revs) = {
        let p = session.project();
        let b = crate::schemcmd::blocks(p, ask.design.as_deref(), ask.block.as_deref())?[0];
        let (_, chosen) = crate::schemcmd::pick_layer(p, b, ask.layer.as_deref())?;
        let revs = revisions(p, b);
        let k = format!("{ask:?}\u{0}{}\u{0}vs {rev}\u{0}{key}", revision(&revs));
        (b.id.clone(), chosen, k, revs)
    };
    drop(keying);
    let text = match session.scene(&scene_key) {
        Some(t) => t,
        None => {
            let then_laying = crate::profile::stage("scene.compare.then");
            let laid = session.laid_at(&key, &then, &block, layer.as_ref());
            drop(then_laying);
            let against = Against {
                rev,
                commit: &commit,
                then: &then,
                laid: &laid,
            };
            let t = std::sync::Arc::new(scene_with(
                session.project(),
                ask,
                Some(&against),
                Some(revs),
            )?);
            session.keep_scene(scene_key, t.clone());
            t
        }
    };
    Ok(crate::proto::Answer::raw(Raw::Result(
        text.as_ref().clone(),
    )))
}

/// Where a view is (plan 3.B): the design whose layer is drawn, the
/// block, its sheet's ID and the layer as asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub design: Option<String>,
    pub block: String,
    pub sheet: String,
    pub layer: Option<String>,
}

/// The [`Shown`] a view asks for: a design's root block unless `block`,
/// its first sheet in canvas order unless `sheet` (an ID or a name), the
/// layer `layer` names (`not_found` if none). Sheets come from the
/// block's layout file where it reads, else from laying it out.
pub fn place(
    p: &Project,
    design: Option<&str>,
    block: Option<&str>,
    sheet: Option<&str>,
    layer: Option<&str>,
) -> Result<Shown> {
    let b = crate::schemcmd::blocks(p, design, block)?[0];
    let (_, chosen) = crate::schemcmd::pick_layer(p, b, layer)?;
    let sheets = match &b.layout {
        Some(Ok(l)) => sheets_of(l),
        _ => sheets_of(
            &schem::lay(p, b, None, &[], ryusch::input::Relayout::None)?
                .outcome
                .layout,
        ),
    };
    Ok(Shown {
        design: chosen.map(|l| l.design.to_string()),
        block: b.id.to_string(),
        sheet: sheet_named(&b.id, &sheets, sheet)?,
        layer: layer.map(str::to_owned),
    })
}

/// Where a reference is drawn: the view that shows it, its box there,
/// and the camera that frames that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub shown: Shown,
    pub boxed: Rect,
    pub camera: crate::view::Camera,
}

/// Where `reference` (resolved as `r`) is drawn for a participant whose
/// view is `now`: the sheet `now` shows (its layer kept) when it draws it,
/// else the first in canvas order that does. A net, rail or port is found
/// by its wires, junctions, flags and labels; a pin by where wires meet
/// it, a grid step round; an instance of a stack by the stack's front
/// symbol. Drawn on no sheet is `invalid_param` (`reason: not_drawn`).
pub fn locate(
    p: &Project,
    r: &crate::refs::Resolved,
    reference: &str,
    now: &crate::view::View,
) -> Result<Found> {
    use crate::refs::Kind;
    let b = crate::write::block(p, &r.block)?;
    let here = now.block.as_deref() == Some(r.block.as_str());
    let layer = if here { now.layer.clone() } else { None };
    let mut laid = schem::lay(p, b, None, &[], ryusch::input::Relayout::None)?;
    let (_, chosen) = crate::schemcmd::show_layer(p, b, &mut laid, layer.as_deref())?;
    let layout = &laid.outcome.layout;
    let mut order = ryusch::canvas::order(layout);
    if let Some(i) = now
        .sheet
        .as_ref()
        .filter(|_| here)
        .and_then(|s| order.iter().position(|x| x == s))
    {
        let s = order.remove(i);
        order.insert(0, s);
    }
    // What draws it, by reference path.
    let target = match r.kind {
        Kind::Instance => {
            let iid = reference.rsplit_once("instance:").map_or("", |(_, i)| i);
            let front = laid
                .built
                .stacks
                .iter()
                .find(|(_, list)| list.iter().any(|m| m.as_str() == iid))
                .map_or_else(|| iid.to_owned(), |(f, _)| f.to_string());
            format!("{}/instance:{front}", r.block)
        }
        _ => r.owner.clone(),
    };
    let labels = format!("{}/label:", r.block);
    let a_net = matches!(r.kind, Kind::Net | Kind::Rail | Kind::Port);
    // Painted as `scene` paints in the light theme: the same pens, so the
    // same boxes (colours move no box).
    let looks = crate::schemcmd::looks(p, b, &laid.built, layout, Theme::Light);
    for sid in order {
        let boxed = if r.kind == Kind::Pin {
            pins(&b.id, &laid, &sid, &BTreeMap::new())
                .into_iter()
                .find(|x| x.reference == reference)
                .map(|x| Rect::new(x.at, x.at).grow(ryusch::geom::GRID))
        } else {
            let look = looks.get(&sid).cloned().unwrap_or_default();
            let painted = ryusch::paint::sheet_in(&laid.built.input, layout, &sid, &look);
            let mut boxed: Option<Rect> = None;
            for (it, key) in painted.items.iter().zip(&painted.owners) {
                let Some(key) = key else { continue };
                let o = schem::ref_path(&b.id, key);
                let its_label = a_net
                    && o.strip_prefix(&labels)
                        .and_then(|rest| rest.rsplit_once('@'))
                        .is_some_and(|(net, _)| format!("{}/{net}", r.block) == target);
                if (o == target || its_label)
                    && let Some(x) = item_box(it)
                {
                    boxed = Some(boxed.map_or(x, |y| y.union(x)));
                }
            }
            boxed
        };
        if let Some(boxed) = boxed {
            return Ok(Found {
                shown: Shown {
                    design: chosen.as_ref().map(|l| l.design.to_string()),
                    block: r.block.clone(),
                    sheet: sid,
                    layer,
                },
                camera: crate::view::Camera::framing(boxed),
                boxed,
            });
        }
    }
    Err(Error::new(
        Code::InvalidParam,
        format!("{reference} is drawn on no sheet of block {}", r.block),
    )
    .with("ref", reference)
    .with("reason", "not_drawn"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryusch::paint::Layer;
    use serde_json::{Value, json};

    /// A design committed, then `r1`'s value edited: what `scene
    /// --compare HEAD` answers, against what `compare::marks` decides.
    #[test]
    fn a_compare_scene_lists_what_compare_decides() {
        use crate::project::ProjectKind;
        use crate::project::tests::{design_in, manifest};
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        crate::git::tests::git(dir.path(), &["init", "-q"]);
        manifest(&board, ProjectKind::Design, &[]);
        design_in(&board);
        crate::git::tests::git(dir.path(), &["add", "."]);
        crate::git::tests::git(dir.path(), &["commit", "-q", "-m", "c0"]);
        let r1 = board.join("blocks/top/components/r1.json");
        let mut c: Value = serde_json::from_slice(&std::fs::read(&r1).unwrap()).unwrap();
        c["value"] = json!("22k");
        std::fs::write(&r1, crate::canonical::to_string(&c)).unwrap();
        let mut s = crate::session::Session::open(&board).unwrap();
        let ask = Ask {
            block: Some("top".into()),
            ..Ask::default()
        };
        let text = |a: crate::proto::Answer| match a.raw {
            Some(ryu_session::rpc::Raw::Result(t)) => t,
            other => panic!("{other:?}"),
        };
        let v: Value =
            serde_json::from_str(&text(answer_compare(&mut s, &ask, "HEAD").unwrap())).unwrap();
        assert_eq!(v["against"]["rev"], "HEAD");
        assert_eq!(v["against"]["commit"].as_str().unwrap().len(), 40);
        assert!(v["against"].get("invalid").is_none());
        let owners = v["owners"].as_array().unwrap();
        let marked: Vec<(&str, &str)> = owners
            .iter()
            .filter_map(|o| Some((o["ref"].as_str()?, o["mark"].as_str()?)))
            .collect();
        assert!(marked.contains(&("top/r1", "changed")), "{marked:?}");
        assert!(
            owners.iter().any(|o| o.get("mark").is_none()),
            "unchanged owners carry no mark"
        );
        assert_eq!(
            v["counts"]["changed"],
            json!(marked.iter().filter(|m| m.1 == "changed").count())
        );
        assert!(v["ghosts"].is_array() && v["leaders"].is_array());
        // The same as compare::marks decides for the sheet.
        let (_, then) = s.at("HEAD").unwrap();
        let p = s.project();
        let b = &p.conn.blocks[&Id::parse("top", "block").unwrap()];
        let laid = schem::lay(p, b, None, &[], ryusch::input::Relayout::None).unwrap();
        let old = crate::compare::laid_then(&then, &b.id, None);
        let m = crate::compare::marks(p, &laid, &then, old.as_ref(), &b.id, "HEAD");
        let sid = v["sheet"].as_str().unwrap();
        let want: BTreeSet<String> = m[sid]
            .marks
            .keys()
            .map(|k| schem::ref_path(&b.id, k))
            .collect();
        let got: BTreeSet<String> = marked.iter().map(|(r, _)| (*r).to_owned()).collect();
        assert_eq!(got, want);
        // Every scene names the diff colours in its paper.
        assert_eq!(v["paper"]["diff"]["added"], "#18306e");
        let plain: Value = serde_json::from_str(&scene(s.project(), &ask).unwrap()).unwrap();
        assert_eq!(plain["paper"]["diff"], v["paper"]["diff"]);
        assert!(plain.get("against").is_none() && plain.get("ghosts").is_none());
        // Drawn once: the next ask is the kept scene.
        let n = s.scenes.len();
        answer_compare(&mut s, &ask, "HEAD").unwrap();
        assert_eq!(s.scenes.len(), n);
        // Against the working files: refused.
        let e = answer_compare(&mut s, &ask, "working").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    fn line(x: Nm) -> Item {
        Item::Polyline {
            points: vec![[x, 0], [x, 1_000_000]],
            stroke: Rgb(0, 0, 0),
            fill: None,
            width: 150_000,
            dash: false,
        }
    }

    fn painted(last: Item) -> Painted {
        Painted {
            items: vec![
                Item::Begin(Layer::Frames),
                line(0),
                Item::End,
                line(1),
                line(2),
                last,
            ],
            owners: vec![
                None,
                Some("region:r1".into()),
                None,
                Some("u1:1".into()),
                Some("u1:2".into()),
                Some("sda".into()),
            ],
            ..Painted::default()
        }
    }

    #[test]
    fn every_item_names_its_owner_and_owners_hash_their_own_items() {
        let block = Id::parse("top", "block").unwrap();
        let parts: BTreeSet<&str> = ["u1:1", "u1:2"].into();
        let under = [line(-5)];
        let o = owned(
            &block,
            &under,
            [10, 20],
            &painted(line(3)),
            &parts,
            None,
            &BTreeSet::new(),
            &|_| None,
            &|_| (Vec::new(), Vec::new()),
        );
        let items: Value = serde_json::from_str(&o.items).unwrap();
        let owners: Value = serde_json::from_str(&o.owners).unwrap();
        let of: Vec<Value> = items
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["owner"].clone())
            .collect();
        assert_eq!(
            of,
            [
                json!(null),
                json!(null),
                json!(0),
                json!(null),
                json!(1),
                json!(1),
                json!(2)
            ]
        );
        // The paper's items come first, moved into the sheet's frame.
        assert_eq!(items[0]["points"], json!([[5, 20], [5, 1_000_020]]));
        assert_eq!(
            items[1],
            json!({"owner": null, "type": "begin", "layer": "frames"})
        );
        let refs: Vec<&str> = owners
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["ref"].as_str().unwrap())
            .collect();
        assert_eq!(refs, ["top/region:r1", "top/u1", "top/sda"]);
        let kinds: Vec<&str> = owners
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["region", "component", "net"]);
        // A unit of several is one owner: both units' lines, half a pen round.
        assert_eq!(
            owners[1]["box"],
            json!([[-75_000, -75_001], [75_003, 1_075_001]])
        );
        assert_eq!(o.index["top/u1"], 1);
        // The units drawn here, as `place` names them (ryueda 25.D).
        assert_eq!(owners[1]["units"], json!(["u1:1", "u1:2"]));
        assert!(owners[0].get("units").is_none() && owners[2].get("units").is_none());
        // Another line for sda moves sda's hash alone.
        let again = owned(
            &block,
            &under,
            [10, 20],
            &painted(line(4)),
            &parts,
            None,
            &BTreeSet::new(),
            &|_| None,
            &|_| (Vec::new(), Vec::new()),
        );
        let after: Value = serde_json::from_str(&again.owners).unwrap();
        for i in 0..2 {
            assert_eq!(after[i]["hash"], owners[i]["hash"], "{i}");
        }
        assert_ne!(after[2]["hash"], owners[2]["hash"]);
        assert_eq!(owners[2]["hash"].as_str().unwrap().len(), 32);
    }

    #[test]
    fn labels_name_their_net_and_text_is_measured() {
        let block = Id::parse("top", "block").unwrap();
        let text = Item::Text {
            text: "SDA".into(),
            at: [0, 0],
            size: 1_270_000,
            anchor: Anchor::Start,
            vertical: true,
            colour: Rgb(1, 2, 3),
            bold: false,
        };
        let p = Painted {
            items: vec![text],
            owners: vec![Some("label:sda@u1:2/5".into())],
            ..Painted::default()
        };
        let o = owned(
            &block,
            &[],
            [0, 0],
            &p,
            &BTreeSet::new(),
            None,
            &BTreeSet::new(),
            &|_| None,
            &|_| (Vec::new(), Vec::new()),
        );
        let owners: Value = serde_json::from_str(&o.owners).unwrap();
        assert_eq!(owners[0]["ref"], "top/label:sda@u1/5");
        assert_eq!(owners[0]["kind"], "label");
        assert_eq!(owners[0]["net"], "top/sda");
        let items: Value = serde_json::from_str(&o.items).unwrap();
        let w = ryusch::font::width_in(
            "SDA",
            Font {
                size: 1_270_000,
                weight: Weight::Regular,
            },
        );
        assert_eq!(items[0]["width"], json!(w));
        assert_eq!(items[0]["colour"], "#010203");
        // Reading upwards: its box stands on its baseline's start.
        let b = &owners[0]["box"];
        assert!(b[1][1].as_i64().unwrap() >= w, "{b}");
        assert!(b[0][0].as_i64().unwrap() < 0, "{b}");
    }

    /// #1218: an owner whose reference holds a generated ID carries the
    /// name people read: a port's name, a label's net or rail, a rail's.
    #[test]
    fn ports_labels_rails_and_nets_are_named_in_a_scene() {
        use crate::project::tests::{design_in, library_in, manifest};
        use crate::project::{Project, ProjectKind};
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let p = Project::load(&board).unwrap();
        let mut named = Vec::new();
        for block in ["top", "s"] {
            let ask = Ask {
                block: Some(block.into()),
                ..Ask::default()
            };
            let v: Value = serde_json::from_str(&scene(&p, &ask).unwrap()).unwrap();
            for o in v["owners"].as_array().unwrap() {
                let kind = o["kind"].as_str().unwrap();
                match kind {
                    "port" | "label" | "rail" | "net" => {
                        let name = o["name"].as_str().unwrap_or_else(|| panic!("{o}"));
                        assert!(!name.is_empty(), "{o}");
                        named.push((o["ref"].as_str().unwrap().to_owned(), name.to_owned()));
                    }
                    _ => assert!(o.get("name").is_none(), "{o}"),
                }
            }
        }
        assert!(
            named
                .iter()
                .any(|(r, n)| r.starts_with("s/port:") && n == "SDA"),
            "{named:?}"
        );
    }

    /// A scene lints its layout once: the rules' scores are the lint's,
    /// never a second lint's (ryueda 26.A, #1892: the second cost the
    /// redraw bars 27 ms on the strict runner).
    #[test]
    fn a_scene_lints_its_layout_once() {
        use crate::project::tests::{design_in, library_in, manifest};
        use crate::project::{Project, ProjectKind};
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let p = Project::load(&board).unwrap();
        let ask = Ask {
            block: Some("top".into()),
            ..Ask::default()
        };
        let runs = || crate::schem::LINT_RUNS.with(std::cell::Cell::get);
        let before = runs();
        let text = scene(&p, &ask).unwrap();
        assert_eq!(runs() - before, 1, "lints in one scene");
        // The sheet's score is still in the head.
        let v: Value = serde_json::from_str(&text).unwrap();
        assert!(v["score"].is_u64(), "{}", v["score"]);
    }

    #[test]
    fn a_projects_sheet_is_a_whole_scene() {
        use crate::project::tests::{design_in, library_in, manifest};
        use crate::project::{Project, ProjectKind};
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let p = Project::load(&board).unwrap();
        let ask = Ask {
            block: Some("top".into()),
            ..Ask::default()
        };
        let text = scene(&p, &ask).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["block"], "top");
        assert_eq!(v["theme"], "light");
        assert_eq!(v["sheet"], v["sheets"][0]["sheet"]);
        let owners = v["owners"].as_array().unwrap();
        let items = v["items"].as_array().unwrap();
        for it in items {
            if let Some(i) = it["owner"].as_u64() {
                assert!((i as usize) < owners.len(), "{it}");
            }
        }
        // The paper's items come first and belong to no one.
        assert!(items[0]["owner"].is_null() && items[0]["type"] == "polyline");
        let refs: Vec<&str> = owners.iter().map(|o| o["ref"].as_str().unwrap()).collect();
        assert!(refs.contains(&"top/r1"), "{refs:?}");
        let pin = v["pins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["ref"] == "top/r1/1")
            .unwrap();
        assert_eq!(pin["net"], "top/sda");
        assert_eq!(
            owners[pin["owner"].as_u64().unwrap() as usize]["ref"],
            "top/r1"
        );
        assert!(v["revisions"]["block/top"].is_string());
        assert_eq!(v["revision"].as_str().unwrap().len(), 32);
        // The same files, the same text; dark another paper.
        assert_eq!(scene(&p, &ask).unwrap(), text);
        let dark = scene(
            &p,
            &Ask {
                theme: Theme::Dark,
                ..ask.clone()
            },
        )
        .unwrap();
        let d: Value = serde_json::from_str(&dark).unwrap();
        assert_ne!(d["paper"]["colour"], v["paper"]["colour"]);
        assert_eq!(d["owners"].as_array().unwrap().len(), owners.len());
        // A sheet the block hasn't.
        let e = scene(
            &p,
            &Ask {
                sheet: Some("nope".into()),
                ..ask
            },
        )
        .unwrap_err();
        assert_eq!(e.code, Code::SheetNotFound);
        assert_eq!(e.details["sheets"], v["sheets"]);
    }

    #[test]
    fn a_session_keeps_scenes_by_what_they_were_drawn_from() {
        use crate::project::ProjectKind;
        use crate::project::tests::{design_in, library_in, manifest};
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let mut s = crate::session::Session::open(&board).unwrap();
        let ask = Ask {
            block: Some("top".into()),
            ..Ask::default()
        };
        let text = |a: crate::proto::Answer| match a.raw {
            Some(ryu_session::rpc::Raw::Result(t)) => t,
            other => panic!("{other:?}"),
        };
        let one = text(answer(&mut s, &ask).unwrap());
        assert_eq!(text(answer(&mut s, &ask).unwrap()), one);
        assert_eq!(s.scenes.len(), 1, "drawn once");
        let r1 = board.join("blocks/top/components/r1.json");
        let mut c: Value = serde_json::from_slice(&std::fs::read(&r1).unwrap()).unwrap();
        c["value"] = json!("22k");
        std::fs::write(&r1, crate::canonical::to_string(&c)).unwrap();
        s.refresh_changes().unwrap();
        let two = text(answer(&mut s, &ask).unwrap());
        assert_ne!(two, one);
        assert_eq!(s.scenes.len(), 2);
        assert!(two.contains("22k"));
    }
}
