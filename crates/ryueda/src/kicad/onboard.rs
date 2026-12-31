//! What the names in a board's custom rules mean on it (ryueda 16.J): its
//! classes, nets, layers and parts, and the rooms its rules' courtyards
//! and rule areas become.

use super::board::{copper, pts_contour};
use super::cond::{By, Names, glob};
use super::dru::ByQuery;
use super::outline::{Piece, closed};
use super::pcb::Pcb;
use super::sexpr::Sexpr;
use crate::board::file::Contour;
use crate::board::room::Room;
use crate::footprint::{Footprint, Shape};
use crate::import::model::{Key, NetRef};
use crate::query::Query;
use crate::symbol::Point;
use std::collections::{BTreeMap, BTreeSet};

/// A part as its board has it.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub uuid: String,
    pub reference: String,
    /// `<library>:<name>`.
    pub footprint: String,
    pub sheet: String,
    pub classes: Vec<String>,
    /// Its courtyard where it stands.
    pub courtyard: Option<Contour>,
}

impl Part {
    /// `node`'s part, `f` its footprint and `pt` where it puts a point.
    pub fn new(
        node: &Sexpr,
        uuid: &str,
        reference: &str,
        f: &Footprint,
        pt: &dyn Fn(Point) -> Point,
    ) -> Part {
        let on = |layer: &str| {
            let shapes: Vec<&Shape> = f
                .graphics
                .values()
                .filter(|g| g.layer == layer)
                .map(|g| &g.shape)
                .collect();
            courtyard(&shapes, pt)
        };
        Part {
            uuid: uuid.to_owned(),
            reference: reference.to_owned(),
            footprint: node.arg(0, "").unwrap_or("").to_owned(),
            sheet: node
                .child("sheetname")
                .and_then(|s| s.arg(0, "").ok())
                .unwrap_or("")
                .to_owned(),
            classes: node
                .child("component_classes")
                .map(|c| {
                    c.children("class")
                        .filter_map(|c| c.arg(0, "").ok().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            courtyard: on("courtyard.top").or_else(|| on("courtyard.bottom")),
        }
    }
}

/// The one loop `shapes` draw, placed.
fn courtyard(shapes: &[&Shape], pt: &dyn Fn(Point) -> Point) -> Option<Contour> {
    let mut pieces = Vec::new();
    let mut ring = |points: &[Point]| {
        for (i, p) in points.iter().enumerate() {
            let q = points[(i + 1) % points.len()];
            if *p != q {
                pieces.push(Piece::new(pt(*p), pt(q), None));
            }
        }
    };
    for s in shapes {
        match s {
            Shape::Rect { start, end, .. } => {
                ring(&[*start, [end[0], start[1]], *end, [start[0], end[1]]]);
            }
            Shape::Polygon { points, .. } => ring(points),
            _ => {}
        }
    }
    for s in shapes {
        match s {
            Shape::Line { start, end, .. } => pieces.push(Piece::new(pt(*start), pt(*end), None)),
            Shape::Arc {
                start, mid, end, ..
            } => pieces.push(Piece::new(pt(*start), pt(*end), Some(pt(*mid)))),
            Shape::Circle {
                center: [x, y],
                radius_nm: r,
                ..
            } => {
                let (a, b) = (pt([x - r, *y]), pt([x + r, *y]));
                pieces.push(Piece::new(a, b, Some(pt([*x, y + r]))));
                pieces.push(Piece::new(b, a, Some(pt([*x, y - r]))));
            }
            _ => {}
        }
    }
    closed(pieces)
}

pub struct OnBoard<'a> {
    pub pcb: &'a Pcb,
    /// Its copper layers' count.
    pub n: usize,
    pub classes: BTreeSet<String>,
    pub nets: BTreeMap<String, NetRef>,
    pub parts: Vec<Part>,
    /// The project's least hole, and its vias' least ring.
    pub least: (i64, i64),
}

/// A room's name for a part's courtyard, and for a rule area's outline.
const COURTYARD: &str = "Courtyard ";
const AREA: &str = "Area ";

impl OnBoard<'_> {
    /// The areas of the board, by their rooms' names.
    fn areas(&self) -> Vec<(String, &super::pcb::Zone)> {
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        self.pcb
            .zones
            .iter()
            .filter(|z| !z.name.is_empty() && !z.teardrop)
            .map(|z| {
                let k = seen.entry(&z.name).or_default();
                *k += 1;
                let more = if *k > 1 {
                    format!(" {k}")
                } else {
                    String::new()
                };
                (format!("{AREA}{}{more}", z.name), z)
            })
            .collect()
    }

    /// The rooms the rules `by` name, and the parts whose courtyards some
    /// of them are.
    pub fn rooms(&self, by: &[ByQuery]) -> (BTreeMap<Key, Room>, Vec<String>) {
        let mut names = BTreeSet::new();
        for r in by {
            for q in std::iter::once(&r.scope).chain(&r.scope2) {
                q.walk("", &mut |_, t| {
                    if let Query::Region(r) | Query::Touching(r) = t {
                        names.insert(r.clone());
                    }
                });
            }
        }
        let areas = self.areas();
        let mut out = BTreeMap::new();
        let mut over = Vec::new();
        for name in names {
            let part = self.part_of(&name);
            let contour = match &part {
                Some(p) => self
                    .parts
                    .iter()
                    .find(|x| x.reference == *p)
                    .and_then(|x| x.courtyard.clone()),
                None => areas
                    .iter()
                    .find(|(n, _)| *n == name)
                    .and_then(|(_, z)| pts_contour(&z.polygon)),
            };
            over.extend(part);
            if let Some(contour) = contour {
                out.insert(
                    Key::new("room", name),
                    Room {
                        contour,
                        sides: Vec::new(),
                        // No part belongs in it: it is where its rules
                        // apply.
                        parts: Query::Not(Box::new(Query::Everything(true))),
                        strict: false,
                    },
                );
            }
        }
        (out, over)
    }

    /// The nets `r` names, each with its reference.
    pub fn nets_of(&self, r: &ByQuery) -> BTreeMap<String, NetRef> {
        let mut out = BTreeMap::new();
        for q in std::iter::once(&r.scope).chain(&r.scope2) {
            q.walk("", &mut |_, t| {
                if let Query::Net(n) = t
                    && let Some(to) = self.nets.get(n)
                {
                    out.insert(n.clone(), to.clone());
                }
            });
        }
        out
    }
}

impl Names for OnBoard<'_> {
    fn classes(&self, pattern: &str) -> Vec<String> {
        self.classes
            .iter()
            .filter(|c| glob(pattern, c))
            .cloned()
            .collect()
    }

    fn nets(&self, pattern: &str) -> Vec<String> {
        self.nets
            .keys()
            .filter(|n| glob(pattern, n))
            .cloned()
            .collect()
    }

    fn layers(&self, name: &str) -> Vec<String> {
        self.pcb
            .copper
            .iter()
            .filter(|l| match name {
                "outer" => matches!(l.as_str(), "F.Cu" | "B.Cu"),
                "inner" => !matches!(l.as_str(), "F.Cu" | "B.Cu"),
                _ => glob(name, l),
            })
            .filter_map(|l| copper(l, self.n))
            .map(|l| l.short())
            .collect()
    }

    fn parts(&self, by: By, pattern: &str) -> Vec<String> {
        if by == By::Group {
            // Only a group of parts: what else one holds no query names.
            let mut out = Vec::new();
            for (_, members) in self.pcb.groups.iter().filter(|(n, _)| glob(pattern, n)) {
                for m in members {
                    match self.parts.iter().find(|p| p.uuid == *m) {
                        Some(p) => out.push(p.reference.clone()),
                        None => return Vec::new(),
                    }
                }
            }
            return out;
        }
        self.parts
            .iter()
            .filter(|p| !p.reference.is_empty())
            .filter(|p| match by {
                By::Reference => glob(pattern, &p.reference),
                By::Footprint => glob(pattern, &p.footprint),
                By::Sheet => glob(pattern, &p.sheet),
                By::Class => p.classes.iter().any(|c| glob(pattern, c)),
                By::Group => false,
            })
            .map(|p| p.reference.clone())
            .collect()
    }

    fn courtyard(&self, part: &str) -> Option<String> {
        self.parts
            .iter()
            .any(|p| p.reference == part && p.courtyard.is_some())
            .then(|| format!("{COURTYARD}{part}"))
    }

    /// Half of it, or the project's least hole where its ring fits.
    fn drill_of(&self, d: i64) -> i64 {
        let (hole, ring) = self.least;
        if d / 2 < hole && d - hole >= 2 * ring.max(1) {
            hole
        } else {
            d / 2
        }
    }

    fn part_of(&self, room: &str) -> Option<String> {
        room.strip_prefix(COURTYARD).map(str::to_owned)
    }

    fn area(&self, name: &str) -> Vec<(String, Vec<String>)> {
        self.areas()
            .into_iter()
            .filter(|(_, z)| glob(name, &z.name) && pts_contour(&z.polygon).is_some())
            .map(|(room, z)| {
                let mut on: Vec<String> = Vec::new();
                for l in &z.layers {
                    match l.as_str() {
                        "F&B.Cu" => on.extend(self.layers("outer")),
                        l => on.extend(self.layers(l)),
                    }
                }
                on.dedup();
                (room, on)
            })
            .filter(|(_, on)| !on.is_empty())
            .collect()
    }
}
