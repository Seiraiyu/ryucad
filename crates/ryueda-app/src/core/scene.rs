//! A sheet as the daemon's `scene` answers it (design 519, plan 3.B),
//! read into what the canvas draws and picks over. Coordinates become
//! millimetres (the answer's nanometres over 10⁶, the unit
//! `ryu_app::canvas` works in), y up; colours become egui's. Nothing here
//! lays out or paints a schematic: the daemon did.

use eframe::egui::Color32;
use serde_json::Value;
use std::collections::BTreeMap;

pub use ryu_app::canvas::P;

/// Nanometres a millimetre.
pub const NM: f64 = 1e6;

/// Where a text's `at` is along its width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

/// One drawn thing, in millimetres.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Polyline {
        points: Vec<P>,
        stroke: Color32,
        fill: Option<Color32>,
        width: f64,
        dash: bool,
    },
    Circle {
        center: P,
        radius: f64,
        stroke: Option<Color32>,
        fill: Option<Color32>,
        width: f64,
    },
    Arc {
        start: P,
        mid: P,
        end: P,
        stroke: Color32,
        width: f64,
    },
    Bezier {
        points: Vec<P>,
        stroke: Color32,
        width: f64,
    },
    /// A region's frame (dashed unless `frame` is false) and its title's tab.
    Frame {
        rect: [P; 2],
        title_tab: Option<[P; 2]>,
        stroke: Color32,
        paper: Color32,
        width: f64,
        frame: bool,
    },
    Bus {
        points: Vec<P>,
        stroke: Color32,
        width: f64,
    },
    /// `width` is the width SVG stretches the text to (`textLength`).
    Text {
        text: String,
        at: P,
        size: f64,
        anchor: Anchor,
        vertical: bool,
        colour: Color32,
        bold: bool,
        width: f64,
    },
    /// A PNG drawn into `rect` (a title block's logo, plan 18.A).
    Image {
        rect: [P; 2],
        png: std::sync::Arc<Vec<u8>>,
    },
}

/// An item with its owner's index and the PDF layer it is in, if any.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub owner: Option<usize>,
    pub layer: Option<String>,
    /// The ghost it draws (an index into [`Scene::ghosts`]): what only
    /// the compared revision draws, owned by no one.
    pub ghost: Option<usize>,
    pub shape: Shape,
}

/// How a compare marks an owner (plan 13.A).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diff {
    Added,
    Changed,
    Moved,
}

/// A compare's counts: a sheet's, or the shown sheet's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub added: u64,
    pub changed: u64,
    pub moved: u64,
    pub removed: u64,
}

impl Counts {
    pub fn total(&self) -> u64 {
        self.added + self.changed + self.moved + self.removed
    }

    pub(crate) fn read(v: &Value) -> Option<Counts> {
        Some(Counts {
            added: v["added"].as_u64()?,
            changed: v["changed"].as_u64()?,
            moved: v["moved"].as_u64()?,
            removed: v["removed"].as_u64()?,
        })
    }
}

/// What a compare scene is against.
#[derive(Clone, Debug, PartialEq)]
pub struct Against {
    pub rev: String,
    pub commit: String,
    /// The revision's block's error when it doesn't lay out there.
    pub invalid: Option<Value>,
}

/// What only the revision draws: its reference, kind and box. Its items
/// are the scene's with `ghost` naming it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ghost {
    pub reference: String,
    pub kind: String,
    pub boxed: Option<[P; 2]>,
}

/// The theme's compare colours (`diff_added`, `diff_changed`,
/// `diff_removed`): a project's style recolours them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffColours {
    pub added: Color32,
    pub changed: Color32,
    pub removed: Color32,
}

/// A leader's pen, millimetres: half `ryusch`'s line, as SVG draws it.
pub const LEADER: f64 = 0.125;

/// An owner: what its items draw, by stable reference.
#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub reference: String,
    /// `component`, `net`, `label`, `port`, `rail`, `bus`, `region`,
    /// `note` or `instance`.
    pub kind: String,
    /// A label's net.
    pub net: Option<String>,
    /// What people call it (#1218): a port's, label's, rail's or net's
    /// name.
    pub name: Option<String>,
    pub boxed: Option<[P; 2]>,
    pub hash: String,
    /// Its compare mark, in a compare scene.
    pub mark: Option<Diff>,
    /// A component mid-merge, drawn at the value its file holds (#1103).
    pub unsettled: bool,
    /// A harness's leaves (plan 18.C), in its type's order.
    pub members: Vec<String>,
    /// The leaves a harness's line or connector carries.
    pub carries: Vec<String>,
    /// The units of a component of several this sheet draws, as `place`
    /// names them (`u2:1`; ryueda 25.D).
    pub units: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub reference: String,
    pub owner: Option<usize>,
    /// Where wires meet it.
    pub at: P,
    /// Where it meets the body.
    pub base: P,
    pub number: String,
    pub name: String,
    pub kind: String,
    pub net: Option<String>,
    pub nc: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub code: String,
    pub severity: String,
    pub message: String,
    pub refs: Vec<String>,
    /// A user rule's finding (ryueda 18.D): the rule's full ID, and its
    /// own what, why and fix.
    pub rule: Option<String>,
    pub words: Option<(String, String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Paper {
    pub size: P,
    pub rect: [P; 2],
    pub colour: Color32,
    pub canvas: Color32,
    /// The theme's compare colours (`paper.diff`), when the daemon names
    /// them.
    pub diff: Option<DiffColours>,
}

/// One sheet of a block, as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub block: String,
    pub design: Option<String>,
    /// The layer drawn (`stack_path`), if any, and the block's layers.
    pub layer: Option<String>,
    pub layers: Vec<String>,
    pub sheet: String,
    pub name: String,
    /// The block's sheets in canvas order, `(id, name)`.
    pub sheets: Vec<(String, String)>,
    pub theme: String,
    pub revision: String,
    pub revisions: BTreeMap<String, Value>,
    pub paper: Paper,
    pub score: Option<u64>,
    pub stale: bool,
    /// The block's faults, when it is drawn from its last good layout.
    pub invalid: Option<Value>,
    pub findings: Vec<Finding>,
    pub pins: Vec<Pin>,
    pub items: Vec<Item>,
    pub owners: Vec<Owner>,
    index: BTreeMap<String, usize>,
    /// The revision's commit, when this is a revision's sheet (`scene
    /// --rev`): read only.
    pub commit: Option<String>,
    pub against: Option<Against>,
    pub counts: Option<Counts>,
    pub ghosts: Vec<Ghost>,
    /// Each sheet's counts in a compare, by sheet ID.
    pub sheet_counts: BTreeMap<String, Counts>,
    /// The sheets only the revision has, `(id, name)`.
    pub removed_sheets: Vec<(String, String)>,
}

/// An error code as the CLI's envelope writes it (`not_found`).
pub fn code_word(code: ryu_doc::error::Code) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// `#rrggbb`.
pub fn colour(s: &str) -> Option<Color32> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some(Color32::from_rgb(b(0)?, b(2)?, b(4)?))
}

fn mm(v: &Value) -> Option<f64> {
    Some(v.as_i64()? as f64 / NM)
}

fn point(v: &Value) -> Option<P> {
    Some([mm(&v[0])?, mm(&v[1])?])
}

fn points(v: &Value) -> Option<Vec<P>> {
    v.as_array()?.iter().map(point).collect()
}

fn rect(v: &Value) -> Option<[P; 2]> {
    Some([point(&v[0])?, point(&v[1])?])
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

fn shape(v: &Value) -> Option<Shape> {
    let stroke = || colour(v["stroke"].as_str()?);
    let fill = || v["fill"].as_str().and_then(colour);
    let width = || mm(&v["width"]);
    Some(match v["type"].as_str()? {
        "polyline" => Shape::Polyline {
            points: points(&v["points"])?,
            stroke: stroke()?,
            fill: fill(),
            width: width()?,
            dash: v["dash"].as_bool().unwrap_or(false),
        },
        "circle" => Shape::Circle {
            center: point(&v["center"])?,
            radius: mm(&v["radius"])?,
            stroke: v["stroke"].as_str().and_then(colour),
            fill: fill(),
            width: width()?,
        },
        "arc" => Shape::Arc {
            start: point(&v["start"])?,
            mid: point(&v["mid"])?,
            end: point(&v["end"])?,
            stroke: stroke()?,
            width: width()?,
        },
        "bezier" => Shape::Bezier {
            points: points(&v["points"])?,
            stroke: stroke()?,
            width: width()?,
        },
        "bus" => Shape::Bus {
            points: points(&v["points"])?,
            stroke: stroke()?,
            width: width()?,
        },
        "frame" => Shape::Frame {
            rect: rect(&v["rect"])?,
            title_tab: rect(&v["title_tab"]),
            stroke: stroke()?,
            paper: colour(v["paper"].as_str()?)?,
            width: width()?,
            frame: v["frame"].as_bool().unwrap_or(true),
        },
        "text" => Shape::Text {
            text: text(&v["text"])?,
            at: point(&v["at"])?,
            size: mm(&v["size"])?,
            anchor: match v["anchor"].as_str()? {
                "middle" => Anchor::Middle,
                "end" => Anchor::End,
                _ => Anchor::Start,
            },
            vertical: v["vertical"].as_bool().unwrap_or(false),
            colour: colour(v["colour"].as_str()?)?,
            bold: v["bold"].as_bool().unwrap_or(false),
            width: mm(&v["width"])?,
        },
        "image" => Shape::Image {
            rect: rect(&v["rect"])?,
            png: std::sync::Arc::new(base64_decode(v["png"].as_str()?)?),
        },
        _ => return None,
    })
}

/// Standard Base64, padded: an image's bytes in a scene.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(u32::from(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    };
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for c in b.chunks(4) {
        let pad = c.iter().rev().take_while(|x| **x == b'=').count();
        if pad > 2 {
            return None;
        }
        let mut n = 0u32;
        for (i, x) in c.iter().enumerate() {
            n |= if *x == b'=' { 0 } else { val(*x)? } << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

impl Scene {
    /// A `scene` answer; `None` if it isn't one.
    pub fn from_json(v: &Value) -> Option<Scene> {
        let mut items = Vec::new();
        let mut layer: Option<String> = None;
        for it in v["items"].as_array()? {
            match it["type"].as_str()? {
                "begin" => layer = text(&it["layer"]),
                "end" => layer = None,
                _ => {
                    // An item a newer ryueda draws that this window
                    // doesn't know is left out, not the scene (plan 18.A).
                    let Some(shape) = shape(it) else { continue };
                    items.push(Item {
                        owner: it["owner"].as_u64().map(|n| n as usize),
                        layer: layer.clone(),
                        ghost: None,
                        shape,
                    });
                }
            }
        }
        let owners: Vec<Owner> = v["owners"]
            .as_array()?
            .iter()
            .map(|o| {
                Some(Owner {
                    reference: text(&o["ref"])?,
                    kind: text(&o["kind"])?,
                    net: text(&o["net"]),
                    name: text(&o["name"]),
                    boxed: rect(&o["box"]),
                    hash: text(&o["hash"])?,
                    mark: match o["mark"].as_str() {
                        Some("added") => Some(Diff::Added),
                        Some("changed") => Some(Diff::Changed),
                        Some("moved") => Some(Diff::Moved),
                        _ => None,
                    },
                    unsettled: o["unsettled"].as_bool().unwrap_or(false),
                    members: ryu_app::people::strings(&o["members"]),
                    carries: ryu_app::people::strings(&o["carries"]),
                    units: ryu_app::people::strings(&o["units"]),
                })
            })
            .collect::<Option<_>>()?;
        let index: BTreeMap<String, usize> = owners
            .iter()
            .enumerate()
            .map(|(i, o)| (o.reference.clone(), i))
            .collect();
        let pins = v["pins"]
            .as_array()?
            .iter()
            .map(|p| {
                Some(Pin {
                    reference: text(&p["ref"])?,
                    owner: p["owner"].as_u64().map(|n| n as usize),
                    at: point(&p["at"])?,
                    base: point(&p["base"])?,
                    number: text(&p["number"])?,
                    name: text(&p["name"]).unwrap_or_default(),
                    kind: text(&p["type"]).unwrap_or_default(),
                    net: text(&p["net"]),
                    nc: p["nc"].as_bool().unwrap_or(false),
                })
            })
            .collect::<Option<_>>()?;
        let findings = v["findings"]
            .as_array()?
            .iter()
            .map(|f| Finding {
                code: text(&f["code"]).unwrap_or_default(),
                severity: text(&f["severity"]).unwrap_or_default(),
                message: text(&f["message"]).unwrap_or_default(),
                refs: ryu_app::people::strings(&f["refs"]),
                rule: text(&f["details"]["rule"]),
                words: (f["source"] == "rule").then(|| {
                    let t = |k: &str| text(&f[k]).unwrap_or_default();
                    (t("what"), t("why"), t("fix"))
                }),
            })
            .collect();
        let p = &v["paper"];
        let diff = (|| {
            let d = &p["diff"];
            Some(DiffColours {
                added: colour(d["added"].as_str()?)?,
                changed: colour(d["changed"].as_str()?)?,
                removed: colour(d["removed"].as_str()?)?,
            })
        })();
        let listed = v["sheets"].as_array()?;
        let named = |s: &Value| Some((text(&s["sheet"])?, text(&s["name"]).unwrap_or_default()));
        let sheets: Vec<(String, String)> = listed
            .iter()
            .filter(|s| s["removed"] != true)
            .filter_map(named)
            .collect();
        let removed_sheets = listed
            .iter()
            .filter(|s| s["removed"] == true)
            .filter_map(named)
            .collect();
        let sheet_counts = listed
            .iter()
            .filter_map(|s| Some((text(&s["sheet"])?, Counts::read(&s["counts"])?)))
            .collect();
        // A compare's ghosts are drawn first, owned by no one; its
        // leaders last, their parts'.
        let mut ghosts = Vec::new();
        let mut first = Vec::new();
        for g in v["ghosts"].as_array().into_iter().flatten() {
            let (Some(reference), Some(sh)) = (text(&g["ref"]), shape(g)) else {
                continue;
            };
            first.push(Item {
                owner: None,
                layer: None,
                ghost: Some(ghosts.len()),
                shape: sh,
            });
            ghosts.push(Ghost {
                reference,
                kind: text(&g["kind"]).unwrap_or_default(),
                boxed: rect(&g["box"]),
            });
        }
        first.append(&mut items);
        let mut items = first;
        if let Some(d) = diff {
            for l in v["leaders"].as_array().into_iter().flatten() {
                let (Some(r), Some(from), Some(to)) =
                    (text(&l["ref"]), point(&l["from"]), point(&l["to"]))
                else {
                    continue;
                };
                items.push(Item {
                    owner: index.get(&r).copied(),
                    layer: None,
                    ghost: None,
                    shape: Shape::Polyline {
                        points: vec![from, to],
                        stroke: d.changed,
                        fill: None,
                        width: LEADER,
                        dash: true,
                    },
                });
            }
        }
        Some(Scene {
            block: text(&v["block"])?,
            design: text(&v["design"]),
            layer: text(&v["layer"]["stack_path"]).filter(|s| !s.is_empty()),
            layers: v["layers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| text(&l["stack_path"]))
                .collect(),
            sheet: text(&v["sheet"])?,
            name: text(&v["name"]).unwrap_or_default(),
            sheets,
            theme: text(&v["theme"]).unwrap_or_default(),
            revision: text(&v["revision"]).unwrap_or_default(),
            revisions: v["revisions"]
                .as_object()
                .map(|m| m.clone().into_iter().collect())
                .unwrap_or_default(),
            paper: Paper {
                size: point(&p["size"])?,
                rect: rect(&p["rect"])?,
                colour: colour(p["colour"].as_str()?)?,
                canvas: colour(p["canvas"].as_str()?)?,
                diff,
            },
            score: v["score"].as_u64(),
            stale: v["stale"].as_bool().unwrap_or(false),
            invalid: v.get("invalid").cloned().filter(|x| !x.is_null()),
            findings,
            pins,
            items,
            owners,
            index,
            commit: text(&v["commit"]),
            against: v.get("against").filter(|a| a.is_object()).and_then(|a| {
                Some(Against {
                    rev: text(&a["rev"])?,
                    commit: text(&a["commit"]).unwrap_or_default(),
                    invalid: a.get("invalid").cloned().filter(|x| !x.is_null()),
                })
            }),
            counts: Counts::read(&v["counts"]),
            ghosts,
            sheet_counts,
            removed_sheets,
        })
    }

    /// Whether this is a revision's sheet (`scene --rev`): read only.
    pub fn read_only(&self) -> bool {
        self.commit.is_some()
    }

    /// The owner with this reference, by index.
    pub fn owner(&self, reference: &str) -> Option<usize> {
        self.index.get(reference).copied()
    }

    /// What a harness member's reference (`<block>/harness:<id>/<leaf>`,
    /// plan 18.C) lights: every owner of that harness carrying the leaf
    /// (its line's segments, its connectors), and the leaf's net, as its
    /// connector's entry names it. Empty for any other reference.
    pub fn lit_by(&self, reference: &str) -> Vec<usize> {
        let Some((harness, leaf)) = reference
            .split_once("/harness:")
            .and_then(|(b, rest)| Some((b, rest.split_once('/')?)))
            .map(|(b, (id, leaf))| (format!("{b}/harness:{id}"), leaf))
        else {
            return Vec::new();
        };
        let connector = format!("{harness}#1");
        let mut out: Vec<usize> = self
            .owners
            .iter()
            .enumerate()
            .filter(|(_, o)| {
                (o.reference == harness || o.reference == connector)
                    && o.carries.iter().any(|c| c == leaf)
            })
            .map(|(i, _)| i)
            .collect();
        // The entry carrying it: named by the leaf, or by its top member
        // when that member's one leaf here is it.
        let top = leaf.split('.').next().unwrap_or(leaf);
        let prefix = format!("{connector}/");
        let net = self
            .pins
            .iter()
            .filter(|p| p.reference.starts_with(&prefix))
            .find(|p| p.name == leaf)
            .or_else(|| {
                self.pins
                    .iter()
                    .filter(|p| p.reference.starts_with(&prefix))
                    .find(|p| p.name == top)
            })
            .and_then(|p| p.net.as_deref());
        if let Some(i) = net.and_then(|n| self.owner(n)) {
            out.push(i);
        }
        out
    }

    /// The name of the owner at `reference`, if the scene gives one.
    pub fn name_of(&self, reference: &str) -> Option<&str> {
        self.owner(reference)
            .and_then(|i| self.owners[i].name.as_deref())
    }

    /// The hover's tooltip at `h`: a pin's number, name, kind and net; a
    /// named owner's name, then its kind (#1218); else its reference. A
    /// ghost (`ghost`) or a pick on a read-only sheet says so on its
    /// second line, at revision `rev`.
    pub fn tip(&self, h: &str, ghost: bool, read_only: bool, rev: &str) -> String {
        let first = self.name_of(h).unwrap_or(h);
        if ghost {
            return format!("{first}\nremoved in working");
        }
        if read_only {
            return format!("{first}\nat {rev}, read only");
        }
        if let Some(p) = self.pins.iter().find(|p| p.reference == h) {
            return format!(
                "{}\n{} {} ({})\nnet {}",
                p.reference,
                p.number,
                p.name,
                p.kind,
                p.net.as_deref().unwrap_or("none")
            );
        }
        match self.owner(h) {
            Some(i) if self.owners[i].name.is_some() => {
                format!("{first}\n{}", self.owners[i].kind)
            }
            _ => h.to_owned(),
        }
    }

    /// Whether a `project.changed`'s `changed` keys touch what this scene
    /// is drawn from (design 519: re-ask only the sheets whose block's
    /// revision moved).
    pub fn moved_by(&self, changed: &Value) -> bool {
        changed
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|k| self.revisions.contains_key(k))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A small scene as `ryueda scene` answers it: a resistor with two
    /// pins, a net's wire and label, a region frame in the frames layer.
    pub(crate) fn small() -> Value {
        json!({
            "block": "top", "design": "d", "layer": null, "layers": [],
            "sheet": "s1", "name": "Power", "sheets": [{"sheet": "s1", "name": "Power"}, {"sheet": "s2", "name": "IO"}],
            "theme": "light", "revision": "r0", "revisions": {"block/top": "a", "layout/top": "b", "style": "c"},
            "paper": {"size": [297000000, 210000000], "rect": [[-10000000, -20000000], [287000000, 190000000]],
                      "colour": "#ffffff", "canvas": "#808080"},
            "score": 912, "findings": [{"code": "sch_crossing", "severity": "warning", "message": "m", "refs": ["top/r1"]}],
            "pins": [
                {"ref": "top/r1/1", "owner": 0, "at": [0, 0], "base": [2540000, 0], "number": "1", "name": "~", "type": "passive", "net": "top/sda", "nc": false},
                {"ref": "top/r1/2", "owner": 0, "at": [10160000, 0], "base": [7620000, 0], "number": "2", "name": "~", "type": "passive", "net": null, "nc": false}
            ],
            "items": [
                {"owner": null, "type": "polyline", "points": [[-10000000, -20000000], [287000000, -20000000]], "stroke": "#000000", "fill": null, "width": 250000, "dash": false},
                {"owner": 0, "type": "polyline", "points": [[2540000, -1000000], [7620000, -1000000], [7620000, 1000000], [2540000, 1000000], [2540000, -1000000]], "stroke": "#202020", "fill": "#ffffe0", "width": 250000, "dash": false},
                {"owner": 0, "type": "text", "text": "R1", "at": [5080000, 2000000], "size": 1270000, "anchor": "middle", "vertical": false, "colour": "#202020", "bold": false, "width": 1600000},
                {"owner": 1, "type": "polyline", "points": [[-5080000, 0], [0, 0]], "stroke": "#008000", "fill": null, "width": 250000, "dash": false},
                {"owner": 1, "type": "circle", "center": [0, 0], "radius": 500000, "stroke": null, "fill": "#008000", "width": 0},
                {"owner": 2, "type": "text", "text": "SDA", "at": [-5080000, 500000], "size": 1270000, "anchor": "end", "vertical": false, "colour": "#008000", "bold": false, "width": 2400000},
                {"owner": null, "type": "begin", "layer": "frames"},
                {"owner": 3, "type": "frame", "rect": [[-20000000, -10000000], [20000000, 10000000]], "title_tab": [[-20000000, 10000000], [-5000000, 13000000]], "stroke": "#a0a0a0", "paper": "#ffffff", "width": 250000, "frame": true},
                {"owner": null, "type": "end"},
                {"owner": 0, "type": "arc", "start": [0, 0], "mid": [1, 1], "end": [2, 0], "stroke": "#202020", "width": 1},
                {"owner": 0, "type": "bezier", "points": [[0, 0], [1, 2], [2, 0]], "stroke": "#202020", "width": 1}
            ],
            "owners": [
                {"ref": "top/r1", "kind": "component", "net": null, "box": [[2400000, -1200000], [7800000, 2700000]], "hash": "h-r1"},
                {"ref": "top/sda", "kind": "net", "net": null, "box": [[-5200000, -600000], [600000, 600000]], "hash": "h-sda"},
                {"ref": "top/label:sda@1", "kind": "label", "net": "top/sda", "name": "SDA", "box": [[-7500000, 400000], [-5000000, 1800000]], "hash": "h-l"},
                {"ref": "top/region:power", "kind": "region", "net": null, "box": [[-20100000, -10100000], [20100000, 13100000]], "hash": "h-reg"}
            ]
        })
    }

    /// Plan 18.C: a harness scene: its line carrying SPI.SCK and LED1,
    /// its connector carrying SPI.SCK by entry SPI (pin on top/sck), and
    /// the net top/sck.
    pub(crate) fn scene_with_harness() -> Scene {
        let mut v = small();
        let owners = v["owners"].as_array_mut().unwrap();
        owners.push(json!({"ref": "top/harness:io", "kind": "harness", "net": null, "name": "IO", "box": null, "hash": "h-h",
            "members": ["SPI.SCK", "LED1"], "carries": ["SPI.SCK", "LED1"]}));
        owners.push(json!({"ref": "top/harness:io#1", "kind": "harness", "net": null, "name": "IO", "box": null, "hash": "h-c",
            "carries": ["SPI.SCK"]}));
        owners.push(
            json!({"ref": "top/sck", "kind": "net", "net": null, "box": null, "hash": "h-sck"}),
        );
        v["pins"].as_array_mut().unwrap().push(json!(
            {"ref": "top/harness:io#1/SPI", "owner": 5, "at": [0, 0], "base": [1, 0], "number": "SPI", "name": "SPI", "type": "bidirectional", "net": "top/sck", "nc": false}
        ));
        Scene::from_json(&v).expect("a scene")
    }

    #[test]
    fn picking_a_member_lights_what_carries_it_and_its_net() {
        let sc = scene_with_harness();
        let lit = sc.lit_by("top/harness:io/SPI.SCK");
        let refs: Vec<&str> = lit
            .iter()
            .map(|i| sc.owners[*i].reference.as_str())
            .collect();
        assert_eq!(refs, ["top/harness:io", "top/harness:io#1", "top/sck"]);
        let led = sc.lit_by("top/harness:io/LED1");
        assert_eq!(led.len(), 1, "the line; no connector entry carries LED1");
        assert!(sc.lit_by("top/sck").is_empty());
        assert_eq!(sc.owners[4].members, ["SPI.SCK", "LED1"]);
    }

    /// Plan 18.A: an image item reads; an item this window doesn't know
    /// is left out, not the whole scene.
    #[test]
    fn an_image_item_reads_and_an_unknown_item_is_skipped() {
        let mut v = small();
        let n = v["items"].as_array().unwrap().len();
        let items = v["items"].as_array_mut().unwrap();
        items.push(json!({"owner": null, "type": "image", "rect": [[0, 0], [1000000, 1000000]], "png": "iVBORw=="}));
        items.push(json!({"owner": 0, "type": "hologram"}));
        let sc = Scene::from_json(&v).expect("a scene");
        assert_eq!(
            sc.items.len(),
            n - 2 + 1,
            "begin and end aren't items; the hologram is skipped"
        );
        assert!(
            matches!(&sc.items.last().unwrap().shape, Shape::Image { png, .. } if png.as_slice() == b"\x89PNG")
        );
    }

    /// #1218: an owner's name is read, and the hover's tooltip says it,
    /// then its kind; a pin's tooltip is as before; a ghost's and a
    /// read-only sheet's keep their second line.
    #[test]
    fn a_named_owners_tooltip_is_its_name() {
        let sc = Scene::from_json(&small()).unwrap();
        assert_eq!(sc.name_of("top/label:sda@1"), Some("SDA"));
        assert_eq!(sc.name_of("top/r1"), None);
        assert_eq!(
            sc.tip("top/label:sda@1", false, false, "HEAD"),
            "SDA\nlabel"
        );
        assert_eq!(sc.tip("top/r1", false, false, "HEAD"), "top/r1");
        assert_eq!(
            sc.tip("top/label:sda@1", false, true, "HEAD"),
            "SDA\nat HEAD, read only"
        );
        assert_eq!(
            sc.tip("top/c3", true, false, "HEAD"),
            "top/c3\nremoved in working"
        );
    }

    /// [`small`] as `scene --compare HEAD` answers it: r1 changed, the
    /// net added, a ghost of a removed capacitor, r1 moved with a leader,
    /// sheet s2 changed and s3 only at the revision.
    pub(crate) fn compared() -> Value {
        let mut v = small();
        v["owners"][0]["mark"] = json!("moved");
        v["owners"][1]["mark"] = json!("added");
        v["against"] = json!({"rev": "HEAD", "commit": "c0ffee0000000000000000000000000000000000"});
        v["counts"] = json!({"added": 1, "changed": 0, "moved": 1, "removed": 1});
        v["leaders"] = json!([{"ref": "top/r1", "from": [0, -5080000], "to": [2540000, -1000000]}]);
        v["sheets"] = json!([
            {"sheet": "s1", "name": "Power", "counts": {"added": 1, "changed": 0, "moved": 1, "removed": 1}},
            {"sheet": "s2", "name": "IO", "counts": {"added": 0, "changed": 2, "moved": 0, "removed": 0}},
            {"sheet": "s3", "name": "Old", "removed": true}
        ]);
        v["paper"]["diff"] =
            json!({"added": "#1a7f37", "changed": "#9a6700", "removed": "#cf222e"});
        v["ghosts"] = json!([
            {"ref": "top/c3", "kind": "component", "box": [[30000000, 0], [32540000, 2540000]],
             "type": "polyline", "points": [[30000000, 0], [32540000, 2540000]], "stroke": "#cf222e", "fill": null, "width": 250000, "dash": true}
        ]);
        v
    }

    #[test]
    fn a_compare_scene_reads_marks_ghosts_leaders_and_counts() {
        let s = Scene::from_json(&compared()).unwrap();
        let a = s.against.as_ref().unwrap();
        assert_eq!((a.rev.as_str(), a.invalid.is_none()), ("HEAD", true));
        assert_eq!(s.owners[0].mark, Some(Diff::Moved));
        assert_eq!(s.owners[1].mark, Some(Diff::Added));
        assert_eq!(s.owners[2].mark, None);
        assert_eq!(s.counts.unwrap().total(), 3);
        assert_eq!(s.sheets.len(), 2, "a removed sheet isn't a working sheet");
        assert_eq!(s.removed_sheets, [("s3".to_owned(), "Old".to_owned())]);
        assert_eq!(s.sheet_counts["s2"].changed, 2);
        let d = s.paper.diff.unwrap();
        assert_eq!(d.added, Color32::from_rgb(0x1a, 0x7f, 0x37));
        // The ghost is drawn first, owned by no one; the leader last, r1's.
        assert_eq!(s.items[0].ghost, Some(0));
        assert_eq!(s.items[0].owner, None);
        assert_eq!(s.ghosts[0].reference, "top/c3");
        let last = s.items.last().unwrap();
        assert_eq!(last.owner, Some(0));
        let Shape::Polyline {
            points,
            dash,
            stroke,
            ..
        } = &last.shape
        else {
            panic!()
        };
        assert!(*dash);
        assert_eq!(*stroke, d.changed);
        assert_eq!(points[0], [0.0, -5.08]);
        assert!(!s.read_only());
        // A plain scene has none of it; a revision's is read only.
        let plain = Scene::from_json(&small()).unwrap();
        assert!(
            plain.against.is_none() && plain.ghosts.is_empty() && plain.removed_sheets.is_empty()
        );
        let mut v = small();
        v["commit"] = json!("c0ffee0000000000000000000000000000000000");
        assert!(Scene::from_json(&v).unwrap().read_only());
    }

    #[test]
    fn a_scene_reads_in_millimetres_with_owners_layers_and_pins() {
        let s = Scene::from_json(&small()).unwrap();
        assert_eq!(
            (s.block.as_str(), s.sheet.as_str(), s.name.as_str()),
            ("top", "s1", "Power")
        );
        assert_eq!(s.sheets.len(), 2);
        assert_eq!(s.paper.size, [297.0, 210.0]);
        assert_eq!(s.paper.rect, [[-10.0, -20.0], [287.0, 190.0]]);
        assert_eq!(s.items.len(), 9, "begin and end become layers, not items");
        assert_eq!(s.items[0].owner, None);
        let Shape::Polyline {
            points,
            fill,
            width,
            ..
        } = &s.items[1].shape
        else {
            panic!()
        };
        assert_eq!(points[1], [7.62, -1.0]);
        assert!(fill.is_some());
        assert!((width - 0.25).abs() < 1e-12);
        assert_eq!(s.items[6].layer.as_deref(), Some("frames"));
        assert_eq!(s.items[7].layer, None);
        assert_eq!(s.owner("top/sda"), Some(1));
        assert_eq!(s.owners[2].net.as_deref(), Some("top/sda"));
        assert_eq!(s.owners[0].boxed.unwrap()[1], [7.8, 2.7]);
        assert_eq!(s.pins[0].net.as_deref(), Some("top/sda"));
        assert_eq!(s.findings[0].refs, ["top/r1"]);
        assert_eq!(s.score, Some(912));
        let Shape::Text { anchor, width, .. } = &s.items[2].shape else {
            panic!()
        };
        assert_eq!(*anchor, Anchor::Middle);
        assert!((width - 1.6).abs() < 1e-12);
    }

    #[test]
    fn a_change_moves_a_scene_only_through_its_revisions() {
        let s = Scene::from_json(&small()).unwrap();
        assert!(s.moved_by(&json!(["layout/top"])));
        assert!(s.moved_by(&json!(["style", "block/other"])));
        assert!(!s.moved_by(&json!(["block/other", "lib/self"])));
        assert!(!s.moved_by(&json!([])));
    }

    #[test]
    fn colours_parse_and_bad_scenes_are_refused() {
        assert_eq!(colour("#ff8000"), Some(Color32::from_rgb(255, 128, 0)));
        assert_eq!(colour("ff8000"), None);
        assert!(Scene::from_json(&json!({"items": "no"})).is_none());
    }
}
