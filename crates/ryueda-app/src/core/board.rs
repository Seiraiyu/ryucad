//! A board's scene (`board.scene`, design 1035), kept by owner.
//!
//! The window holds owners by reference. An answer's owner sent whole
//! (with `layers`) replaces what the window held; one sent by `hash`
//! alone keeps the held owner, which must have that hash; one the answer
//! doesn't name is dropped. An answer `since` the window's token sends
//! only what changed: those owners replace the held ones, `removed` are
//! dropped, and every other held owner is kept. Polygons come as JSON or
//! as `ryueda.board-planes.1` bytes ([`PLANES`]). Points stay integer
//! nanometres.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use ryu_app::panel::table::Counted;
use serde_json::Value;

/// A ring of points, in nanometres.
pub type Ring = Vec<[i64; 2]>;

/// What one reference draws: a pad, track, via, zone or part.
#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub reference: String,
    pub kind: String,
    pub net: Option<String>,
    pub bbox: [i64; 4],
    pub hash: String,
    /// Layer to polygons, each its outer ring then its holes.
    pub layers: Arc<BTreeMap<String, Vec<Vec<Ring>>>>,
}

/// A layer the board draws, with its side and `board render`'s ink.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub side: String,
    pub colour: [u8; 3],
    pub alpha: u8,
    pub cut: bool,
}

/// A DRC finding, placed where its references are.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub id: String,
    pub code: String,
    pub severity: String,
    pub message: String,
    pub refs: Vec<String>,
    pub at: Option<[i64; 2]>,
    pub waived: bool,
    /// The rule that judged it (16.A's `details.rule`, as the scene
    /// answers it, ryueda 19.D): its Rule button opens the Rules tile.
    pub rule: Option<Value>,
}

/// A board's lint: its score of 100 and its findings.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Lint {
    pub score: i64,
    /// What the score doesn't count that `board lint`'s does (#2793).
    pub leaves_out: Vec<String>,
    pub findings: Counted<Vec<Finding>>,
}

impl Lint {
    /// The score a board should keep (ryueda 16.H's gate): the status bar
    /// warns below it.
    pub const GOOD: i64 = 80;

    /// `board.checked`'s `lint` applied: the score after it, its removed
    /// IDs dropped and its added findings appended.
    fn checked(&mut self, v: &Value) {
        if let Some(n) = v["score"].as_i64() {
            self.score = n;
            self.leaves_out = strings(&v["leaves_out"]);
        }
        moved(&mut self.findings, v);
        // As the scene lists them.
        self.findings.sort_by(|a, b| a.id.cmp(&b.id));
    }
}

/// `findings` with `delta`'s `removed` IDs dropped and its `added`
/// appended (an ID held already replaced).
fn moved(findings: &mut Vec<Finding>, delta: &Value) {
    let removed = strings(&delta["removed"]);
    let added = each(&delta["added"], parse_finding);
    findings.retain(|f| !removed.contains(&f.id) && !added.iter().any(|a| a.id == f.id));
    findings.extend(added);
}

/// One ratsnest line: the nearest points of two islands of a net.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub net: String,
    pub a: [i64; 2],
    pub b: [i64; 2],
}

/// The side a board is seen from: from below, x is mirrored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Top,
    Bottom,
}

impl Side {
    /// The other side.
    pub fn flipped(self) -> Side {
        match self {
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
        }
    }

    /// `top` or `bottom`, as layers name their side.
    pub fn name(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Bottom => "bottom",
        }
    }
}

/// Which layers a preset shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    /// Every layer.
    #[default]
    All,
    /// Every copper layer, the drill and the outline.
    Copper,
    /// The side shown's copper, mask and silk, the drill and the outline
    /// (`board render`'s default layers).
    Side,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::All, Preset::Copper, Preset::Side];

    pub fn title(self) -> &'static str {
        match self {
            Preset::All => "All",
            Preset::Copper => "Copper",
            Preset::Side => "Side",
        }
    }

    fn includes(self, l: &Layer, side: Side) -> bool {
        match self {
            Preset::All => true,
            Preset::Copper => {
                l.name.starts_with("copper.") || l.name == "drill" || l.name == "outline"
            }
            Preset::Side => {
                let s = side.name();
                ["copper", "mask", "silk"]
                    .iter()
                    .any(|k| l.name == format!("{k}.{s}"))
                    || l.name == "drill"
                    || l.name == "outline"
            }
        }
    }
}

/// Single-layer mode (Shift+S, ryueda 19.B, #1582), Altium's three
/// states: off, the other layers dimmed, or the other layers hidden but
/// the drill and the outline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Single {
    #[default]
    Off,
    Dim,
    Hide,
}

impl Single {
    /// The next state, round: off, dimmed, hidden, off.
    pub fn next(self) -> Single {
        match self {
            Single::Off => Single::Dim,
            Single::Dim => Single::Hide,
            Single::Hide => Single::Off,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Single::Off => "All layers",
            Single::Dim => "Others dimmed",
            Single::Hide => "Others hidden",
        }
    }
}

/// A person's look for one board layer (`ui.board_layers`, ryueda 19.B):
/// a colour and an alpha in place of `board render`'s, and whether the
/// layer's pours are drawn as outlines. Never in the project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub colour: Option<[u8; 3]>,
    pub alpha: Option<u8>,
    pub outlined: bool,
}

/// A person's looks, by layer name (`copper.in1`) or kind (`copper`); a
/// layer's own wins over its kind's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Looks(BTreeMap<String, Look>);

impl Looks {
    /// From `ui.board_layers`; what it can't read is left out.
    pub fn from_json(v: &Value) -> Looks {
        let hex = |s: &str| -> Option<[u8; 3]> {
            let s = s.strip_prefix('#').filter(|s| s.len() == 6)?;
            let b = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
            Some([b(0)?, b(2)?, b(4)?])
        };
        let mut out = BTreeMap::new();
        for (k, l) in v.as_object().into_iter().flatten() {
            if !l.is_object() {
                continue;
            }
            out.insert(
                k.clone(),
                Look {
                    colour: l["colour"].as_str().and_then(hex),
                    alpha: l["alpha"].as_u64().and_then(|a| u8::try_from(a).ok()),
                    outlined: l["outlined"].as_bool().unwrap_or(false),
                },
            );
        }
        Looks(out)
    }

    /// As `ui.board_layers` keeps them.
    pub fn to_json(&self) -> Value {
        let mut m = serde_json::Map::new();
        for (k, l) in &self.0 {
            let mut o = serde_json::Map::new();
            if let Some(c) = l.colour {
                o.insert(
                    "colour".into(),
                    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]).into(),
                );
            }
            if let Some(a) = l.alpha {
                o.insert("alpha".into(), a.into());
            }
            if l.outlined {
                o.insert("outlined".into(), true.into());
            }
            m.insert(k.clone(), Value::Object(o));
        }
        Value::Object(m)
    }

    /// Layer `name`'s look: its own, else its kind's, else none.
    pub fn of(&self, name: &str) -> Look {
        let kind = name.split(['.', ':']).next().unwrap_or(name);
        self.0
            .get(name)
            .or_else(|| self.0.get(kind))
            .copied()
            .unwrap_or_default()
    }

    /// Sets a layer's or kind's look; the default look unsets it.
    pub fn set(&mut self, key: &str, look: Look) {
        if look == Look::default() {
            self.0.remove(key);
        } else {
            self.0.insert(key.to_owned(), look);
        }
    }
}

/// A layer's alpha while single-layer mode dims it: a quarter, rounded
/// up.
pub fn dimmed(alpha: u8) -> u8 {
    alpha.div_ceil(4)
}

/// The layers the Board tile draws: a preset, less the layers hidden,
/// plus those checked outside it; the current copper layer and
/// single-layer mode (ryueda 19.B).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layers {
    pub preset: Preset,
    hidden: BTreeSet<String>,
    added: BTreeSet<String>,
    /// The copper layer chosen as current; `None` (or one the board
    /// lacks) is the side's outer one.
    pub current: Option<String>,
    pub single: Single,
}

/// `board render`'s order of kinds; a kind it doesn't know draws last.
const KINDS: [&str; 9] = [
    "copper",
    "mask",
    "paste",
    "silk",
    "fab",
    "courtyard",
    "keepout",
    "drill",
    "outline",
];

impl Layers {
    pub fn preset(p: Preset) -> Layers {
        Layers {
            preset: p,
            ..Layers::default()
        }
    }

    /// Whether these are the preset's layers, none hidden or added.
    pub fn is_preset(&self) -> bool {
        self.hidden.is_empty() && self.added.is_empty()
    }

    /// Another preset, without the last one's hidden or added layers;
    /// the current layer and single-layer mode stay.
    pub fn choose(&mut self, p: Preset) {
        *self = Layers {
            current: self.current.take(),
            single: self.single,
            ..Layers::preset(p)
        };
    }

    /// The current copper layer: the one chosen while the board has it,
    /// else the outer one of the side seen.
    pub fn current<'a>(&'a self, b: &'a Board, side: Side) -> Option<&'a str> {
        self.current
            .as_deref()
            .filter(|c| b.copper.iter().any(|x| x == c))
            .or_else(|| {
                match side {
                    Side::Top => b.copper.first(),
                    Side::Bottom => b.copper.last(),
                }
                .map(String::as_str)
            })
    }

    /// Steps the current layer `by` through the copper layers in stack
    /// order (top first), round from the last to the first (`+` and `-`).
    pub fn step(&mut self, b: &Board, side: Side, by: i64) {
        let n = b.copper.len() as i64;
        if n == 0 {
            return;
        }
        let at = self
            .current(b, side)
            .and_then(|c| b.copper.iter().position(|x| x == c))
            .unwrap_or(0) as i64;
        self.current = Some(b.copper[(at + by).rem_euclid(n) as usize].clone());
    }

    /// The layers to draw, bottom first, each with its colour and alpha
    /// (`looks`' where a person set them, else the answer's):
    /// [`Layers::visible`]'s with the current copper layer over the other
    /// copper layers (the mask and silk still over it). In single-layer
    /// mode the current layer is drawn whatever the preset hides, over
    /// everything but the drill and the outline (its holes cut, the
    /// board's edge seen), and the others are dimmed to a quarter of their
    /// alpha, or hidden but the drill and the outline.
    pub fn drawn<'a>(
        &self,
        b: &'a Board,
        side: Side,
        looks: &Looks,
    ) -> Vec<(&'a Layer, [u8; 3], u8)> {
        let current = self.current(b, side).map(str::to_owned);
        let is_current = |l: &Layer| current.as_deref() == Some(l.name.as_str());
        let over = |l: &Layer| l.name == "drill" || l.name == "outline";
        let mut v = self.visible(b, side);
        if self.single != Single::Off {
            let wanted = |l: &&Layer| is_current(l) || (self.single == Single::Hide && over(l));
            for l in b.layers.iter().filter(wanted) {
                if !v.iter().any(|x| x.name == l.name) {
                    v.push(l);
                }
            }
            if self.single == Single::Hide {
                v.retain(|l| is_current(l) || over(l));
            }
            // Drill, then outline, last.
            v.sort_by_key(|l| (over(l), l.name == "outline"));
        }
        // Off, over the other copper layers, under the mask and silk; in
        // single-layer mode over everything but the drill and outline.
        if let Some(i) = v.iter().position(|l| is_current(l)) {
            let c = v.remove(i);
            let at = if self.single == Single::Off {
                v.iter()
                    .rposition(|l| l.name.starts_with("copper."))
                    .map_or(0, |k| k + 1)
            } else {
                v.iter().position(|l| over(l)).unwrap_or(v.len())
            };
            v.insert(at, c);
        }
        v.into_iter()
            .map(|l| {
                let look = looks.of(&l.name);
                let alpha = look.alpha.unwrap_or(l.alpha);
                let a = if self.single == Single::Dim && !is_current(l) && !over(l) {
                    dimmed(alpha)
                } else {
                    alpha
                };
                (l, look.colour.unwrap_or(l.colour), a)
            })
            .collect()
    }

    pub fn hide(&mut self, name: &str) {
        self.set(name, false);
    }

    /// Shows or hides one layer, whatever the preset says.
    pub fn set(&mut self, name: &str, on: bool) {
        if on {
            self.hidden.remove(name);
            self.added.insert(name.to_owned());
        } else {
            self.added.remove(name);
            self.hidden.insert(name.to_owned());
        }
    }

    pub fn shows(&self, l: &Layer, side: Side) -> bool {
        !self.hidden.contains(&l.name)
            && (self.added.contains(&l.name) || self.preset.includes(l, side))
    }

    /// The layers to composite, first drawn first: by kind in `board
    /// render`'s order, and within a kind the side away from the viewer
    /// first (copper from the far side's layer through the inner ones to
    /// the near side's), so the side shown is on top.
    pub fn visible<'a>(&self, b: &'a Board, side: Side) -> Vec<&'a Layer> {
        let kind = |l: &Layer| {
            let k = l.name.split(['.', ':']).next().unwrap_or_default();
            KINDS.iter().position(|x| *x == k).unwrap_or(KINDS.len())
        };
        // How deep a layer is, seen from the top.
        let depth = |l: &Layer| -> i64 {
            if let Some(i) = b.copper.iter().position(|c| *c == l.name) {
                return i as i64;
            }
            match l.side.as_str() {
                "top" => 0,
                "bottom" => i64::MAX / 2,
                _ => 1,
            }
        };
        let mut out: Vec<&Layer> = b.layers.iter().filter(|l| self.shows(l, side)).collect();
        // Stable: layers of one kind and depth keep the answer's order.
        out.sort_by_key(|l| {
            let d = depth(l);
            (kind(l), if side == Side::Top { -d } else { d })
        });
        out
    }

    /// A frame's drawing ([`Drawing`]): [`Layers::drawn`]'s layers, each
    /// copper layer whose pours a person outlines drawn without them and
    /// followed by their outline, the current layer followed by its pads'
    /// and vias' edges in a lighter tone, and in single-layer mode the
    /// drill only where a hole reaches the current layer (ryueda 19.B).
    pub fn frame(
        &self,
        b: &Board,
        side: Side,
        looks: &Looks,
        cut: &Cut,
        strokes: &mut Strokes,
    ) -> Drawing {
        let current = self.current(b, side).map(str::to_owned);
        let mut d = Drawing::default();
        for (l, colour, alpha) in self.drawn(b, side, looks) {
            d.layers.push((l.name.clone(), colour, alpha, l.cut));
            let name = l.name.as_str();
            if name.starts_with("copper.") && looks.of(name).outlined {
                if let Some(f) = cut.layer(name) {
                    let kept = runs(f, |r| b.owners.get(r).is_none_or(|o| o.kind != "pour"));
                    d.only.insert(name.to_owned(), kept);
                }
                if let Some(f) = strokes.get(b, cut, name, true) {
                    d.layers
                        .push((format!("{name}:pours"), colour, alpha, false));
                    d.extra.push((format!("{name}:pours"), f));
                }
            }
            if current.as_deref() == Some(name)
                && let Some(f) = strokes.get(b, cut, name, false)
            {
                d.layers
                    .push((format!("{name}:edge"), lighter(colour), 255, false));
                d.extra.push((format!("{name}:edge"), f));
            }
            if name == "drill"
                && self.single != Single::Off
                && let (Some(c), Some(f)) = (current.as_deref(), cut.layer(name))
            {
                d.only
                    .insert(name.to_owned(), runs(f, |r| reaches(b, r, c)));
            }
        }
        d
    }
}

/// A layer as the Board tile draws it: its name, colour (sRGB), alpha
/// and whether it cuts (a drill, covered in the background at alpha
/// 255).
pub type Shown = (String, [u8; 3], u8, bool);

/// What a frame of the Board tile draws (ryueda 19.B): the layers in
/// order, with the strokes among them (`<layer>:edge`, `<layer>:pours`)
/// whose fans are in `extra`, and the layers drawn over some of their
/// owners only (`only`: vertex ranges), the rest left out.
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    pub layers: Vec<Shown>,
    pub extra: Vec<(String, Arc<Fans>)>,
    pub only: BTreeMap<String, Vec<Range<usize>>>,
}

/// How wide the current layer's pad and via edges are drawn, and a pour
/// drawn as its outline, in mm (`board render`'s pour outline, and an
/// edge a window sees when it zooms in).
pub const EDGE_MM: f64 = 0.05;
pub const POUR_OUTLINE_MM: f64 = 0.1;

/// A layer's colour halfway to white: its pads' and vias' edges, as
/// `board render` draws them.
pub fn lighter(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| v + (255 - v) / 2)
}

/// The edges of the copper `polys` cover together. A pour comes in pieces
/// cut along straight lines (every 8 mm), so where two meet each has an
/// edge of its own, run the other way: those cancel (#2156), stretch by
/// stretch, as the two sides needn't be split at the same points.
pub fn boundary(polys: &[Vec<Vec<[i64; 2]>>]) -> Vec<[[i64; 2]; 2]> {
    let mut out = Vec::new();
    // The upright and level edges by their line: where each starts and
    // stops, +1 run forwards, -1 backwards.
    let mut lines: BTreeMap<(usize, i64), Vec<(i64, i32)>> = BTreeMap::new();
    for ring in polys.iter().flatten() {
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let Some(k) = (0..2).find(|k| a[*k] == b[*k]) else {
                out.push([a, b]);
                continue;
            };
            let (from, to) = (a[1 - k], b[1 - k]);
            if from == to {
                continue;
            }
            let way = if from < to { 1 } else { -1 };
            let line = lines.entry((k, a[k])).or_default();
            line.push((from.min(to), way));
            line.push((from.max(to), -way));
        }
    }
    for ((k, at), mut stops) in lines {
        stops.sort_unstable();
        let mut way = 0;
        let mut since = 0;
        for (i, (v, d)) in stops.iter().enumerate() {
            if way == 0 {
                since = *v;
            }
            let was = way;
            way += d;
            // All the stops at one point count together.
            if stops.get(i + 1).is_some_and(|n| n.0 == *v) {
                // Undecided until the last of them: keep the stretch open.
                if was != 0 && since < *v {
                    out.push(edge(k, at, since, *v, was));
                    since = *v;
                }
                continue;
            }
            if was != 0 && since < *v {
                out.push(edge(k, at, since, *v, was));
            }
            since = *v;
        }
    }
    out
}

/// The stretch from `a` to `b` of the line whose coordinate `k` is `at`,
/// run backwards when `way` is negative.
fn edge(k: usize, at: i64, a: i64, b: i64, way: i32) -> [[i64; 2]; 2] {
    let p = |v: i64| if k == 0 { [at, v] } else { [v, at] };
    if way > 0 { [p(a), p(b)] } else { [p(b), p(a)] }
}

/// Each ring of `b`'s owners of `kinds` on `layer`, stroked `width` mm
/// wide: a quad along each edge, half a width longer at both ends so
/// corners close, in mm from the board's centre, by owner.
pub fn strokes(b: &Board, layer: &str, kinds: &[&str], width: f64) -> Fans {
    let centre = b.centre();
    let at = |p: [i64; 2]| -> [f64; 2] {
        let q = mm_from(centre, p);
        [f64::from(q[0]), f64::from(q[1])]
    };
    let h = width / 2.0;
    let mut f = Fans::default();
    for o in b
        .owners
        .values()
        .filter(|o| kinds.contains(&o.kind.as_str()))
    {
        let Some(polys) = o.layers.get(layer) else {
            continue;
        };
        let start = f.vertices.len();
        for [a, c] in boundary(polys) {
            let (a, c) = (at(a), at(c));
            let d = [c[0] - a[0], c[1] - a[1]];
            let len = ryu_math::sqrt(d[0] * d[0] + d[1] * d[1]);
            if len == 0.0 {
                continue;
            }
            let u = [d[0] / len * h, d[1] / len * h];
            let (a, c) = ([a[0] - u[0], a[1] - u[1]], [c[0] + u[0], c[1] + u[1]]);
            let q = [
                [a[0] - u[1], a[1] + u[0]],
                [c[0] - u[1], c[1] + u[0]],
                [c[0] + u[1], c[1] - u[0]],
                [a[0] + u[1], a[1] - u[0]],
            ]
            .map(|p| [p[0] as f32, p[1] as f32]);
            f.vertices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
        }
        if f.vertices.len() > start {
            f.owners
                .insert(o.reference.clone(), start..f.vertices.len());
        }
    }
    f
}

/// The ranges of `fans`' vertices whose owners `keep`, neighbours
/// merged: a layer drawn without some of its owners.
pub fn runs(fans: &Fans, keep: impl Fn(&str) -> bool) -> Vec<Range<usize>> {
    let mut owned: Vec<(&String, &Range<usize>)> = fans.owners.iter().collect();
    owned.sort_by_key(|(_, r)| r.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for (o, r) in owned {
        if !keep(o) || r.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == r.start => last.end = r.end,
            _ => out.push(r.clone()),
        }
    }
    out
}

/// Whether owner `r` reaches copper layer `layer`: it draws on it, or on
/// no copper layer at all (an unplated hole).
pub fn reaches(b: &Board, r: &str, layer: &str) -> bool {
    b.owners.get(r).is_none_or(|o| {
        o.layers.contains_key(layer) || !o.layers.keys().any(|k| k.starts_with("copper."))
    })
}

/// Strokes cut for the Board tile ([`strokes`]), by name, each with the
/// layer's fans it was cut beside: cut again only when that layer's fans
/// change.
#[derive(Clone, Debug, Default)]
pub struct Strokes(BTreeMap<String, (Arc<Fans>, Arc<Fans>)>);

impl Strokes {
    /// `<layer>:edge` (pads and vias) or `<layer>:pours`, cut now unless
    /// held for `cut`'s fans of the layer.
    fn get(&mut self, b: &Board, cut: &Cut, layer: &str, pours: bool) -> Option<Arc<Fans>> {
        let source = cut.layers.get(layer)?;
        let name = format!("{layer}:{}", if pours { "pours" } else { "edge" });
        if let Some((s, f)) = self.0.get(&name)
            && Arc::ptr_eq(s, source)
        {
            return Some(Arc::clone(f));
        }
        let f = Arc::new(if pours {
            strokes(b, layer, &["pour"], POUR_OUTLINE_MM)
        } else {
            strokes(b, layer, &["pad", "via"], EDGE_MM)
        });
        self.0.insert(name, (Arc::clone(source), Arc::clone(&f)));
        Some(f)
    }
}

/// The bytes' encoding of a `board.scene` asked with `planes: binary`.
pub const PLANES: &str = "ryueda.board-planes.1";

/// A board as the window holds it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Board {
    pub id: String,
    pub name: String,
    pub revision: String,
    /// The answer's token: the next ask's `since`.
    pub token: Option<String>,
    pub commit: Option<String>,
    pub background: [u8; 3],
    pub copper: Vec<String>,
    /// The bounds of every owner that draws; all zero when none does.
    pub bbox: [i64; 4],
    pub layers: Vec<Layer>,
    pub owners: BTreeMap<String, Owner>,
    pub ratsnest: Vec<Link>,
    pub findings: Counted<Vec<Finding>>,
    /// The daemon's words for the gaps DRC leaves out of `findings`
    /// because only an import's rounding made them short (#2501), with
    /// how many; none when there are none.
    pub import_rounding: Option<String>,
    /// The board's lint (ryueda 16.H); none from a daemon that answers
    /// none.
    pub lint: Option<Lint>,
    pub unplaced: Vec<String>,
    /// Each net's name by its ID (#1587): what the window shows of a net.
    pub nets: BTreeMap<String, String>,
    /// What the board is compared against, when the answer is a compare
    /// (plan 14.B).
    pub compare: Option<BoardCompare>,
}

/// A ghost: the revision's owner, drawn dashed (plan 14.B).
#[derive(Clone, Debug, PartialEq)]
pub struct BoardGhost {
    pub reference: String,
    pub kind: String,
    pub layers: BTreeMap<String, Vec<Vec<Ring>>>,
    /// Over every point; `[MAX, MAX, MIN, MIN]` when it has none.
    pub bbox: [i64; 4],
}

/// A board's compare (plan 14.B): against what, each working owner's
/// mark, the revision's ghosts, moved parts' leaders, the counts and the
/// diff colours.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BoardCompare {
    pub rev: String,
    pub commit: String,
    pub invalid: Option<Value>,
    pub marks: BTreeMap<String, crate::core::scene::Diff>,
    pub ghosts: Vec<BoardGhost>,
    pub leaders: Vec<(String, [i64; 2], [i64; 2])>,
    pub counts: crate::core::scene::Counts,
    pub added: [u8; 3],
    pub changed: [u8; 3],
    pub removed: [u8; 3],
}

impl Board {
    /// A board from a whole answer (no `have`, no `since`).
    pub fn from_json(v: &Value) -> Result<Board, String> {
        Board::default().merged(v)
    }

    /// [`Board::merged_with`] an answer with no bytes.
    pub fn merged(&self, v: &Value) -> Result<Board, String> {
        self.merged_with(v, None)
    }

    /// This board moved on by `v`, whose polygons are `bytes` when it
    /// says its encoding is [`PLANES`]. Owners sent whole replace the
    /// held ones and owners sent by hash keep them. Since a token, the
    /// held owners the answer doesn't name stay and `removed` go;
    /// otherwise they go. A hash the window doesn't hold, or a `since`
    /// that isn't the window's token, is an error: ask again whole.
    pub fn merged_with(&self, v: &Value, bytes: Option<&[u8]>) -> Result<Board, String> {
        let mut planes = match v["binary"]["encoding"].as_str() {
            None => None,
            Some(PLANES) => Some(Planes {
                bytes: bytes.ok_or("binary planes without their bytes")?,
                at: 0,
            }),
            Some(e) => return Err(format!("planes in {e}, not {PLANES}")),
        };
        let since = v["since"].as_str();
        let mut owners = match since {
            Some(t) if self.token.as_deref() == Some(t) => self.owners.clone(),
            Some(t) => {
                return Err(format!(
                    "an answer since {t}, which the window doesn't hold"
                ));
            }
            None => BTreeMap::new(),
        };
        if since.is_some() {
            for r in v["removed"].as_array().ok_or("since without removed")? {
                owners.remove(r.as_str().ok_or("a removed owner that isn't a reference")?);
            }
        }
        for o in v["owners"].as_array().ok_or("no owners")? {
            let r = o["ref"].as_str().ok_or("an owner without ref")?.to_string();
            let hash = o["hash"]
                .as_str()
                .ok_or_else(|| format!("{r}: no hash"))?
                .to_string();
            let owner = if o.get("layers").is_some() {
                parse_owner(&r, &hash, o, planes.as_mut())?
            } else {
                match self.owners.get(&r) {
                    Some(h) if h.hash == hash => h.clone(),
                    _ => return Err(format!("{r}: hash {hash} isn't held")),
                }
            };
            owners.insert(r, owner);
        }
        if let Some(p) = planes
            && p.at != p.bytes.len()
        {
            return Err(format!(
                "{} bytes of planes left over",
                p.bytes.len() - p.at
            ));
        }
        Ok(Board {
            id: str_of(v, "id"),
            name: str_of(v, "name"),
            revision: str_of(v, "revision"),
            token: v["token"].as_str().map(str::to_string),
            commit: v["commit"].as_str().map(str::to_string),
            background: rgb(&v["background"]),
            copper: strings(&v["copper"]),
            bbox: quad(&v["bbox"]),
            layers: each(&v["layers"], parse_layer),
            owners,
            ratsnest: each(&v["ratsnest"], parse_link),
            findings: each(&v["findings"], parse_finding).into(),
            import_rounding: rounding(v),
            lint: v["lint"].is_object().then(|| Lint {
                score: v["lint"]["score"].as_i64().unwrap_or(0),
                leaves_out: strings(&v["lint"]["leaves_out"]),
                findings: each(&v["lint"]["findings"], parse_finding).into(),
            }),
            unplaced: strings(&v["unplaced"]),
            nets: names(&v["nets"]),
            compare: v
                .get("against")
                .filter(|a| a.is_object())
                .map(|a| parse_compare(a, v))
                .transpose()?,
        })
    }

    /// A net's name (#1587), or its ID when the answer names none.
    pub fn net_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.nets.get(id).map_or(id, String::as_str)
    }

    /// The hashes the window holds, for `have`.
    pub fn have(&self) -> Vec<String> {
        self.owners.values().map(|o| o.hash.clone()).collect()
    }

    /// The board's background as the colour marks are held against.
    pub fn paper(&self) -> eframe::egui::Color32 {
        let [r, g, b] = self.background;
        eframe::egui::Color32::from_rgb(r, g, b)
    }

    /// The bbox's centre, in nanometres: where [`Cut`]'s millimetres
    /// start.
    pub fn centre(&self) -> [i64; 2] {
        let b = self.bbox;
        [(b[0] + b[2]) / 2, (b[1] + b[3]) / 2]
    }

    /// `board.checked`'s `delta` applied: its `removed` IDs dropped, its
    /// `added` findings put where the next scene will list them (an ID
    /// held already replaced). The scene lists a board's findings as the
    /// daemon sorts them (`drc::sort`: by code, then references), so the
    /// rows keep their order from this answer to that one (#2090). Their
    /// places come with the next scene.
    pub fn checked(&mut self, delta: &Value) {
        moved(&mut self.findings, delta);
        // Stable, as the daemon's: findings that tie keep their order.
        self.findings
            .sort_by(|a, b| (a.code.as_str(), &a.refs).cmp(&(b.code.as_str(), &b.refs)));
    }

    /// `board.checked`'s word of the gaps only an import's rounding made
    /// short (#2501): absent, there are none.
    pub fn rounded(&mut self, params: &Value) {
        self.import_rounding = rounding(params);
    }

    /// `board.checked`'s `lint` applied, when the scene had one: another
    /// comes whole with the next scene.
    pub fn linted(&mut self, delta: &Value) {
        if let Some(l) = self.lint.as_mut() {
            l.checked(delta);
        }
    }

    /// The box (nm) a finding's Show frames: a [`FRAME_MARGIN`] round its
    /// place, or round its references' owners (an owner, or the owners
    /// under it: `b:R1` holds `b:R1/1`); none when nothing is drawn.
    pub fn finding_box(&self, f: &Finding) -> Option<[i64; 4]> {
        let m = FRAME_MARGIN;
        if let Some([x, y]) = f.at {
            return Some([x - m, y - m, x + m, y + m]);
        }
        let mut b: Option<[i64; 4]> = None;
        for r in &f.refs {
            let r = r.split('#').next().unwrap_or(r);
            let under = format!("{r}/");
            for o in self
                .owners
                .values()
                .filter(|o| o.reference == r || o.reference.starts_with(&under))
                .filter(|o| o.bbox[0] <= o.bbox[2] && o.bbox != [0; 4])
            {
                let q = o.bbox;
                b = Some(b.map_or(q, |a| {
                    [
                        a[0].min(q[0]),
                        a[1].min(q[1]),
                        a[2].max(q[2]),
                        a[3].max(q[3]),
                    ]
                }));
            }
        }
        b.map(|b| [b[0] - m, b[1] - m, b[2] + m, b[3] + m])
    }
}

fn rounding(v: &Value) -> Option<String> {
    v["import_rounding"]["message"].as_str().map(str::to_owned)
}

/// How far (nm) a finding's Show frames round it: 1 mm.
pub const FRAME_MARGIN: i64 = 1_000_000;

/// [`PLANES`]' bytes, read in order: unsigned LEB128 counts, and points
/// as zigzag deltas of x then y from `(0, 0)` for a ring's first point
/// and from the point before after that.
struct Planes<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Planes<'_> {
    fn varint(&mut self) -> Result<u64, String> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self.bytes.get(self.at).ok_or("the planes end early")?;
            self.at += 1;
            n |= u64::from(b & 0x7f) << shift;
            if b < 0x80 {
                return Ok(n);
            }
        }
        Err("a varint longer than 64 bits".into())
    }

    /// A count, no larger than the bytes left could hold.
    fn count(&mut self) -> Result<usize, String> {
        let n = self.varint()?;
        usize::try_from(n)
            .ok()
            .filter(|&n| n <= self.bytes.len() - self.at)
            .ok_or_else(|| format!("a count of {n} past the planes' end"))
    }

    fn signed(&mut self) -> Result<i64, String> {
        let n = self.varint()?;
        Ok(((n >> 1) as i64) ^ -((n & 1) as i64))
    }

    /// One layer's polygons.
    fn layer(&mut self) -> Result<Vec<Vec<Ring>>, String> {
        let polys = self.count()?;
        let mut out = Vec::with_capacity(polys);
        for _ in 0..polys {
            let rings = self.count()?;
            let mut p = Vec::with_capacity(rings);
            for _ in 0..rings {
                let points = self.count()?;
                let mut ring = Vec::with_capacity(points);
                let (mut x, mut y) = (0i64, 0i64);
                for _ in 0..points {
                    x = x.wrapping_add(self.signed()?);
                    y = y.wrapping_add(self.signed()?);
                    ring.push([x, y]);
                }
                p.push(ring);
            }
            out.push(p);
        }
        Ok(out)
    }
}

fn parse_owner(
    reference: &str,
    hash: &str,
    o: &Value,
    planes: Option<&mut Planes>,
) -> Result<Owner, String> {
    let mut layers = BTreeMap::new();
    if let Some(planes) = planes {
        for name in o["layers"]
            .as_array()
            .ok_or_else(|| format!("{reference}: layers isn't a list of names"))?
        {
            let name = name
                .as_str()
                .ok_or_else(|| format!("{reference}: a layer that isn't a name"))?;
            let polys = planes
                .layer()
                .map_err(|m| format!("{reference}: {name}: {m}"))?;
            layers.insert(name.to_string(), polys);
        }
        return Ok(Owner {
            reference: reference.to_string(),
            kind: str_of(o, "kind"),
            net: o["net"].as_str().map(str::to_string),
            bbox: quad(&o["bbox"]),
            hash: hash.to_string(),
            layers: Arc::new(layers),
        });
    }
    layers = json_layers(reference, &o["layers"])?;
    Ok(Owner {
        reference: reference.to_string(),
        kind: str_of(o, "kind"),
        net: o["net"].as_str().map(str::to_string),
        bbox: quad(&o["bbox"]),
        hash: hash.to_string(),
        layers: Arc::new(layers),
    })
}

/// An owner's or ghost's `layers` as JSON: layer to polygons.
fn json_layers(reference: &str, v: &Value) -> Result<BTreeMap<String, Vec<Vec<Ring>>>, String> {
    let mut layers = BTreeMap::new();
    for (name, polys) in v
        .as_object()
        .ok_or_else(|| format!("{reference}: layers isn't an object"))?
    {
        let polys = polys
            .as_array()
            .ok_or_else(|| format!("{reference}: {name} isn't a list"))?
            .iter()
            .map(|p| polygon(p).ok_or_else(|| format!("{reference}: a bad polygon on {name}")))
            .collect::<Result<Vec<_>, _>>()?;
        layers.insert(name.clone(), polys);
    }
    Ok(layers)
}

/// A compare answer's members (plan 14.B): `against` and the answer's
/// `marks`, `ghosts`, `leaders`, `counts` and `diff`.
fn parse_compare(a: &Value, v: &Value) -> Result<BoardCompare, String> {
    use crate::core::scene::Diff;
    let marks = v["marks"]
        .as_object()
        .ok_or("a compare without marks")?
        .iter()
        .map(|(r, m)| {
            let d = match m.as_str() {
                Some("added") => Diff::Added,
                Some("changed") => Diff::Changed,
                Some("moved") => Diff::Moved,
                _ => return Err(format!("{r}: a mark {m}")),
            };
            Ok((r.clone(), d))
        })
        .collect::<Result<_, String>>()?;
    let ghosts = v["ghosts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| {
            let r = g["ref"].as_str().ok_or("a ghost without ref")?.to_owned();
            let layers = json_layers(&r, &g["layers"])?;
            let mut bbox = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
            for p in layers.values().flatten().flatten().flatten() {
                bbox = [
                    bbox[0].min(p[0]),
                    bbox[1].min(p[1]),
                    bbox[2].max(p[0]),
                    bbox[3].max(p[1]),
                ];
            }
            Ok(BoardGhost {
                reference: r,
                kind: str_of(g, "kind"),
                layers,
                bbox,
            })
        })
        .collect::<Result<_, String>>()?;
    let xy = |p: &Value| [p[0].as_i64().unwrap_or(0), p[1].as_i64().unwrap_or(0)];
    Ok(BoardCompare {
        rev: str_of(a, "rev"),
        commit: str_of(a, "commit"),
        invalid: a.get("invalid").cloned(),
        marks,
        ghosts,
        leaders: v["leaders"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| (str_of(l, "ref"), xy(&l["from"]), xy(&l["to"])))
            .collect(),
        counts: crate::core::scene::Counts::read(&v["counts"]).unwrap_or_default(),
        added: rgb(&v["diff"]["added"]),
        changed: rgb(&v["diff"]["changed"]),
        removed: rgb(&v["diff"]["removed"]),
    })
}

/// A polygon: its rings, the outer first.
fn polygon(v: &Value) -> Option<Vec<Ring>> {
    v.as_array()?
        .iter()
        .map(|r| r.as_array()?.iter().map(point).collect())
        .collect()
}

fn point(v: &Value) -> Option<[i64; 2]> {
    Some([v.get(0)?.as_i64()?, v.get(1)?.as_i64()?])
}

fn parse_layer(v: &Value) -> Layer {
    Layer {
        name: str_of(v, "name"),
        side: v["side"].as_str().unwrap_or("both").to_string(),
        colour: rgb(&v["colour"]),
        alpha: v["alpha"]
            .as_u64()
            .map_or(255, |a| u8::try_from(a).unwrap_or(255)),
        cut: v["cut"].as_bool().unwrap_or(false),
    }
}

/// A ratsnest line from `board check`'s connection (`a_at`, `b_at`).
fn parse_link(v: &Value) -> Link {
    Link {
        net: str_of(v, "net"),
        a: point(&v["a_at"]).unwrap_or_default(),
        b: point(&v["b_at"]).unwrap_or_default(),
    }
}

fn parse_finding(v: &Value) -> Finding {
    Finding {
        id: str_of(v, "id"),
        code: str_of(v, "code"),
        severity: str_of(v, "severity"),
        message: str_of(v, "message"),
        refs: strings(&v["refs"]),
        at: point(&v["at"]),
        // The scene says true or false; `board.checked` carries the
        // waiver itself, or nothing.
        waived: match &v["waived"] {
            Value::Bool(w) => *w,
            Value::Null => false,
            _ => true,
        },
        // A check's delta has it among its details.
        rule: (v.get("rule").or_else(|| v["details"].get("rule"))).cloned(),
    }
}

fn each<T>(v: &Value, f: fn(&Value) -> T) -> Vec<T> {
    v.as_array()
        .map(|a| a.iter().map(f).collect())
        .unwrap_or_default()
}

fn str_of(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

fn rgb(v: &Value) -> [u8; 3] {
    let c = |i: usize| {
        v.get(i)
            .and_then(Value::as_u64)
            .map_or(0, |x| u8::try_from(x).unwrap_or(255))
    };
    [c(0), c(1), c(2)]
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// `[x0, y0, x1, y1]`; zeros when null.
fn quad(v: &Value) -> [i64; 4] {
    let c = |i: usize| v.get(i).and_then(Value::as_i64).unwrap_or(0);
    [c(0), c(1), c(2), c(3)]
}

/// A board's fans for the GPU (stencil and cover): per layer, triangles
/// of `[x, y]` in mm from the bbox's centre, and where each owner's lie.
///
/// Every ring fans from its own first point, the outer ring
/// counter-clockwise and holes clockwise: the triangles' signed cover sums
/// to a ring's winding number, so a point's sum over one polygon is 1
/// inside it and 0 elsewhere, whichever point each ring fans from, and
/// over a layer it is the number of polygons covering it. Nonzero is the
/// union, so owners that overlap (a track over a pad, a via in its pour,
/// one part's crossing silk strokes) stay painted where an even-odd count
/// would cancel them (the review of ryueda 14.A). Each ring's own point
/// keeps its triangles inside its own box: a plane's holes fanned from
/// the plane's anchor were slivers across the whole board, thousands of
/// them, which cost the scale board's frame 200 ms of fill (ryueda 14.A's
/// bar).
#[derive(Clone, Debug, Default)]
pub struct Cut {
    pub revision: String,
    /// The bbox's centre, in nanometres.
    pub centre: [i64; 2],
    /// Shared, so a later scene's cut keeps the layers it didn't change
    /// (and the GPU their buffers).
    pub layers: BTreeMap<String, Arc<Fans>>,
    /// The ratsnest and findings ([`overlays`]), drawn over everything.
    pub overlays: Fans,
    /// A compare's ghosts and leaders, dashed ([`compare_fans`]): empty
    /// without one (plan 14.B).
    pub compare: Fans,
}

/// One layer's fan triangles, three vertices each, and each owner's range
/// of vertices.
#[derive(Clone, Debug, Default)]
pub struct Fans {
    pub vertices: Vec<[f32; 2]>,
    pub owners: BTreeMap<String, Range<usize>>,
}

impl Fans {
    /// The number of vertices.
    pub fn len(&self) -> usize {
        self.vertices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    pub fn triangles(&self) -> impl Iterator<Item = [[f32; 2]; 3]> + '_ {
        self.vertices.as_chunks::<3>().0.iter().copied()
    }
}

impl Cut {
    pub fn of(b: &Board) -> Cut {
        Cut::kept(b, None)
    }

    /// The cut of `after`, a later scene of the board this was cut from
    /// (`before`): an owner whose hash `before` held already keeps its
    /// triangles, copied, and only the others are fanned. The same as
    /// [`Cut::of`]`(after)`; a write's scene on the scale board is cut in
    /// a few milliseconds, not a hundred (ryueda 14.A's bar).
    pub fn updated(&self, before: &Board, after: &Board) -> Cut {
        if before.revision != self.revision || before.centre() != after.centre() {
            return Cut::of(after);
        }
        Cut::kept(after, Some((self, before)))
    }

    /// `b`'s cut, an owner's triangles taken from `kept`'s cut when its
    /// board held that owner with the same hash, and a layer none of whose
    /// owners changed shared whole. Owners, the held board's and each held
    /// layer's, are walked side by side in reference order, each layer's
    /// vertices counted before its buffer is made, and its owners built at
    /// once from that order: on the scale board, lookups one at a time,
    /// a buffer grown as it filled and 15 million vertices copied when
    /// one track changed cost a write's redraw 100 ms.
    fn kept(b: &Board, kept: Option<(&Cut, &Board)>) -> Cut {
        struct Count<'a> {
            name: &'a str,
            vertices: usize,
            owners: usize,
            changed: bool,
        }
        let centre = b.centre();
        let mm = |p: [i64; 2]| mm_from(centre, p);
        // Which owners the held board had as they are, and each layer's
        // size and whether any of its owners changed.
        let mut held = kept.map(|(_, before)| before.owners.iter().peekable());
        let mut same = Vec::with_capacity(b.owners.len());
        let mut counts: Vec<Count> = Vec::new();
        for o in b.owners.values() {
            let s = held.as_mut().is_some_and(|it| {
                while it
                    .next_if(|(r, _)| r.as_str() < o.reference.as_str())
                    .is_some()
                {}
                it.peek()
                    .is_some_and(|(r, h)| **r == o.reference && h.hash == o.hash)
            });
            same.push(s);
            for (l, polys) in o.layers.iter() {
                let n: usize = polys
                    .iter()
                    .flatten()
                    .map(|r| 3 * r.len().saturating_sub(2))
                    .sum();
                let i = match counts.iter().position(|c| c.name == l.as_str()) {
                    Some(i) => i,
                    None => {
                        counts.push(Count {
                            name: l.as_str(),
                            vertices: 0,
                            owners: 0,
                            changed: false,
                        });
                        counts.len() - 1
                    }
                };
                let c = &mut counts[i];
                c.vertices += n;
                c.owners += 1;
                c.changed |= !s;
            }
        }
        // A layer whose owners are all held as they were, and no more of
        // them, is the held layer.
        let shared = |c: &Count| -> Option<Arc<Fans>> {
            let f = kept?.0.layers.get(c.name)?;
            (!c.changed && f.owners.len() == c.owners).then(|| Arc::clone(f))
        };
        struct Building<'a> {
            name: &'a str,
            fans: Fans,
            owners: Vec<(String, Range<usize>)>,
            /// The held layer, and where its owners' walk is.
            held: Option<(&'a Fans, Walk<'a>)>,
        }
        let mut done: Vec<(&str, Arc<Fans>)> = Vec::new();
        let mut building: Vec<Building> = Vec::new();
        for c in &counts {
            match shared(c) {
                Some(f) => done.push((c.name, f)),
                None => building.push(Building {
                    name: c.name,
                    fans: Fans {
                        vertices: Vec::with_capacity(c.vertices),
                        owners: BTreeMap::new(),
                    },
                    owners: Vec::with_capacity(c.owners),
                    held: kept
                        .and_then(|(cut, _)| cut.layers.get(c.name))
                        .map(|f| (&**f, f.owners.iter().peekable())),
                }),
            }
        }
        if !building.is_empty() {
            for (o, s) in b.owners.values().zip(same) {
                for (l, polys) in o.layers.iter() {
                    let Some(at) = building.iter_mut().find(|x| x.name == l.as_str()) else {
                        continue;
                    };
                    let start = at.fans.vertices.len();
                    let old = match (&mut at.held, s) {
                        (Some((fans, it)), true) => {
                            while it
                                .next_if(|(r, _)| r.as_str() < o.reference.as_str())
                                .is_some()
                            {}
                            it.peek()
                                .filter(|(r, _)| **r == o.reference)
                                .map(|(_, range)| &fans.vertices[(*range).clone()])
                        }
                        _ => None,
                    };
                    match old {
                        Some(v) => at.fans.vertices.extend_from_slice(v),
                        None => {
                            for poly in polys.iter() {
                                for (i, ring) in poly.iter().enumerate() {
                                    // Rings are closed implicitly; the two
                                    // edges at the anchor would give
                                    // degenerate triangles, so the fan is
                                    // the ring's n - 2 others.
                                    let Some(&anchor) = ring.first() else {
                                        continue;
                                    };
                                    // The outer ring counter-clockwise and
                                    // holes clockwise, whatever order the
                                    // scene gave, so each polygon winds once.
                                    let flip = (twice_area(ring) > 0) != (i == 0);
                                    let a = mm(anchor);
                                    for w in ring[1..].windows(2) {
                                        let (p, q) = (mm(w[0]), mm(w[1]));
                                        let t = if flip { [a, q, p] } else { [a, p, q] };
                                        at.fans.vertices.extend(t);
                                    }
                                }
                            }
                        }
                    }
                    at.owners
                        .push((o.reference.clone(), start..at.fans.vertices.len()));
                }
            }
        }
        for mut x in building {
            x.fans.owners = x.owners.into_iter().collect();
            done.push((x.name, Arc::new(x.fans)));
        }
        Cut {
            revision: b.revision.clone(),
            centre,
            layers: done.into_iter().map(|(l, f)| (l.to_owned(), f)).collect(),
            overlays: overlays(b),
            compare: compare_fans(b),
        }
    }

    pub fn layer(&self, l: &str) -> Option<&Fans> {
        self.layers.get(l).map(|f| &**f)
    }

    /// The vertices one owner draws on a layer.
    pub fn range(&self, l: &str, owner: &str) -> Option<Range<usize>> {
        self.layers.get(l)?.owners.get(owner).cloned()
    }
}

/// A held layer's owners walked in reference order.
type Walk<'a> = std::iter::Peekable<std::collections::btree_map::Iter<'a, String, Range<usize>>>;

/// Twice `ring`'s signed area (nm²): positive when counter-clockwise.
fn twice_area(ring: &[[i64; 2]]) -> i128 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (p, q) = (ring[i], ring[(i + 1) % n]);
            i128::from(p[0]) * i128::from(q[1]) - i128::from(q[0]) * i128::from(p[1])
        })
        .sum()
}

/// `p` (nm) in millimetres from `centre` (nm), as the GPU takes it.
fn mm_from(centre: [i64; 2], p: [i64; 2]) -> [f32; 2] {
    [
        ((p[0] - centre[0]) as f64 / 1e6) as f32,
        ((p[1] - centre[1]) as f64 / 1e6) as f32,
    ]
}

/// The ratsnest's colour, `board render`'s (sRGB).
pub const RATSNEST: [u8; 3] = [240, 230, 140];
/// An error's ring, `board render`'s finding colour.
pub const ERROR: [u8; 3] = [230, 40, 40];
/// A warning's ring.
pub const WARNING: [u8; 3] = [230, 160, 40];

/// The overlay groups, in the order drawn, with their colours: the keys
/// of [`overlays`]' owners.
pub const OVERLAYS: [(&str, [u8; 3]); 3] = [
    ("ratsnest", RATSNEST),
    ("warning", WARNING),
    ("error", ERROR),
];

/// A dash's length, the gap after it and its width, in mm: ghosts and
/// leaders, as the daemon's renders draw them (plan 14.B).
const DASH_MM: f64 = 0.4;
const GAP_MM: f64 = 0.25;
const PEN_MM: f64 = 0.1;

/// The compare's groups, drawn after the marks and before the overlays:
/// the keys of [`compare_fans`]' owners.
pub const COMPARE: [&str; 2] = ["ghost", "leader"];

/// A compare's ghosts' rings (`"ghost"`) and moved parts' leaders
/// (`"leader"`) as dashed quads in mm from the board's centre; empty
/// without a compare.
pub fn compare_fans(b: &Board) -> Fans {
    let mut f = Fans::default();
    let Some(c) = &b.compare else {
        return f;
    };
    let centre = b.centre();
    let at = |p: [i64; 2]| -> [f64; 2] {
        let q = mm_from(centre, p);
        [f64::from(q[0]), f64::from(q[1])]
    };
    let start = f.vertices.len();
    for g in &c.ghosts {
        for polys in g.layers.values() {
            for poly in polys {
                for ring in poly {
                    let pts: Vec<[f64; 2]> = ring.iter().map(|p| at(*p)).collect();
                    dashed(&mut f.vertices, &pts, true);
                }
            }
        }
    }
    f.owners.insert("ghost".into(), start..f.vertices.len());
    let start = f.vertices.len();
    for (_, a, z) in &c.leaders {
        dashed(&mut f.vertices, &[at(*a), at(*z)], false);
    }
    f.owners.insert("leader".into(), start..f.vertices.len());
    f
}

/// Quads [`PEN_MM`] wide along `pts`' dashes ([`DASH_MM`] on, [`GAP_MM`]
/// off), back to the first point when `closed`; a dash that turns a
/// corner is cut there and goes on.
fn dashed(v: &mut Vec<[f32; 2]>, pts: &[[f64; 2]], closed: bool) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let edges = if closed { n } else { n - 1 };
    let period = DASH_MM + GAP_MM;
    let mut walked = 0.0;
    for i in 0..edges {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = ryu_math::sqrt(d[0] * d[0] + d[1] * d[1]);
        if len == 0.0 {
            continue;
        }
        let u = [d[0] / len, d[1] / len];
        let h = [-u[1] * PEN_MM / 2.0, u[0] * PEN_MM / 2.0];
        let mut k = (walked / period).floor();
        loop {
            let on = k * period - walked;
            if on >= len - 1e-9 {
                break;
            }
            let (s, e) = (on.max(0.0), (on + DASH_MM).min(len));
            if e > s + 1e-9 {
                let p = |t: f64| [a[0] + u[0] * t, a[1] + u[1] * t];
                let (p0, p1) = (p(s), p(e));
                let q = [
                    [p0[0] + h[0], p0[1] + h[1]],
                    [p1[0] + h[0], p1[1] + h[1]],
                    [p1[0] - h[0], p1[1] - h[1]],
                    [p0[0] - h[0], p0[1] - h[1]],
                ]
                .map(|p| [p[0] as f32, p[1] as f32]);
                v.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
            k += 1.0;
        }
        walked += len;
    }
}

/// A ratsnest line's width, and a finding ring's radius and width, in mm.
const LINE_MM: f64 = 0.1;
const RING_MM: f64 = 0.3;
const RING_SEGMENTS: usize = 16;

/// What is drawn over the board's layers and marks, as triangles in mm
/// from the board's [`Board::centre`]: each ratsnest link a quad
/// [`LINE_MM`] wide (`"ratsnest"`), and a ring of [`RING_SEGMENTS`]
/// round each unwaived finding's place, [`RING_MM`] in radius and
/// [`LINE_MM`] wide (`"warning"`, or `"error"` with its centre filled,
/// so errors differ in shape as well as colour). Triangles may overlap:
/// a group is drawn as their union.
pub fn overlays(b: &Board) -> Fans {
    let centre = b.centre();
    let mut f = Fans::default();
    let at = |p: [i64; 2]| -> [f64; 2] {
        let q = mm_from(centre, p);
        [f64::from(q[0]), f64::from(q[1])]
    };
    let quad = |v: &mut Vec<[f32; 2]>, q: [[f64; 2]; 4]| {
        let q = q.map(|p| [p[0] as f32, p[1] as f32]);
        v.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
    };
    let start = f.vertices.len();
    for l in &b.ratsnest {
        let (a, c) = (at(l.a), at(l.b));
        let d = [c[0] - a[0], c[1] - a[1]];
        let len = ryu_math::sqrt(d[0] * d[0] + d[1] * d[1]);
        if len == 0.0 {
            continue;
        }
        let h = LINE_MM / 2.0;
        let n = [-d[1] / len * h, d[0] / len * h];
        quad(
            &mut f.vertices,
            [
                [a[0] + n[0], a[1] + n[1]],
                [c[0] + n[0], c[1] + n[1]],
                [c[0] - n[0], c[1] - n[1]],
                [a[0] - n[0], a[1] - n[1]],
            ],
        );
    }
    f.owners.insert("ratsnest".into(), start..f.vertices.len());
    let unit: Vec<[f64; 2]> = (0..RING_SEGMENTS)
        .map(|k| {
            let (s, c) =
                ryu_math::sin_cos(2.0 * std::f64::consts::PI * k as f64 / RING_SEGMENTS as f64);
            [c, s]
        })
        .collect();
    for severity in ["warning", "error"] {
        let start = f.vertices.len();
        for x in b
            .findings
            .iter()
            .filter(|x| !x.waived && x.severity == severity)
        {
            let Some(p) = x.at else { continue };
            let o = at(p);
            let (r0, r1) = (RING_MM - LINE_MM / 2.0, RING_MM + LINE_MM / 2.0);
            let on = |u: [f64; 2], r: f64| [o[0] + u[0] * r, o[1] + u[1] * r];
            for k in 0..RING_SEGMENTS {
                let (u, w) = (unit[k], unit[(k + 1) % RING_SEGMENTS]);
                quad(
                    &mut f.vertices,
                    [on(u, r0), on(u, r1), on(w, r1), on(w, r0)],
                );
                if severity == "error" {
                    let c = [o[0] as f32, o[1] as f32];
                    let (p, q) = (on(u, r0), on(w, r0));
                    f.vertices
                        .extend([c, [p[0] as f32, p[1] as f32], [q[0] as f32, q[1] as f32]]);
                }
            }
        }
        f.owners.insert(severity.into(), start..f.vertices.len());
    }
    f
}

/// The order picking prefers kinds in: a pad over the via, track or part
/// around it, and so on to the outline; a kind not listed ranks last.
const PICK_RANKS: [&str; 9] = [
    "pad", "via", "track", "part", "pour", "drawing", "keepout", "hole", "outline",
];

fn pick_rank(kind: &str) -> usize {
    PICK_RANKS
        .iter()
        .position(|k| *k == kind)
        .unwrap_or(PICK_RANKS.len())
}

/// Whether `p` is inside a polygon's rings under the even-odd rule: a
/// ray to +x crossing an odd number of edges. Exact: the crossing test is
/// in `i128`.
fn contains(rings: &[Ring], p: [i64; 2]) -> bool {
    let mut odd = false;
    for ring in rings {
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            if (a[1] > p[1]) == (b[1] > p[1]) {
                continue;
            }
            // Where the edge meets y = p.y, is it right of p? The sign of
            // (b - a) × (p - a), turned by the edge's direction in y.
            let cross = i128::from(b[0] - a[0]) * i128::from(p[1] - a[1])
                - i128::from(p[0] - a[0]) * i128::from(b[1] - a[1]);
            if (cross > 0) == (b[1] > a[1]) {
                odd = !odd;
            }
        }
    }
    odd
}

/// The squared distance from `p` to the segment `a`–`b`, in nm²: exact
/// integers but for the one division of a point off the segment's ends.
fn segment_distance2(p: [i64; 2], a: [i64; 2], b: [i64; 2]) -> f64 {
    let d = [i128::from(b[0] - a[0]), i128::from(b[1] - a[1])];
    let ap = [i128::from(p[0] - a[0]), i128::from(p[1] - a[1])];
    let bp = [i128::from(p[0] - b[0]), i128::from(p[1] - b[1])];
    let l2 = d[0] * d[0] + d[1] * d[1];
    let t = ap[0] * d[0] + ap[1] * d[1];
    if l2 == 0 || t <= 0 {
        (ap[0] * ap[0] + ap[1] * ap[1]) as f64
    } else if t >= l2 {
        (bp[0] * bp[0] + bp[1] * bp[1]) as f64
    } else {
        let cross = d[0] * ap[1] - d[1] * ap[0];
        let c = cross as f64;
        c * c / l2 as f64
    }
}

/// The squared distance from `p` to a polygon: 0 inside it, else to its
/// nearest edge.
fn polygon_distance2(rings: &[Ring], p: [i64; 2]) -> f64 {
    if contains(rings, p) {
        return 0.0;
    }
    let mut best = f64::INFINITY;
    for ring in rings {
        for i in 0..ring.len() {
            best = best.min(segment_distance2(p, ring[i], ring[(i + 1) % ring.len()]));
        }
    }
    best
}

/// A part's body: the convex hull of its courtyard, or of all it draws
/// without one. Its shapes are its drawn lines, so its middle is on none
/// of them (#2016).
fn body(o: &Owner) -> Ring {
    let courtyard: Vec<&Vec<Vec<Ring>>> = o
        .layers
        .iter()
        .filter(|(l, _)| l.starts_with("courtyard."))
        .map(|(_, p)| p)
        .collect();
    let of = if courtyard.is_empty() {
        o.layers.values().collect()
    } else {
        courtyard
    };
    hull(
        of.into_iter()
            .flatten()
            .filter_map(|poly| poly.first())
            .flatten()
            .copied()
            .collect(),
    )
}

/// The convex hull of `p`, by Andrew's monotone chain, exact in `i128`.
fn hull(mut p: Vec<[i64; 2]>) -> Ring {
    p.sort_unstable();
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let left = |a: [i64; 2], b: [i64; 2], c: [i64; 2]| {
        i128::from(b[0] - a[0]) * i128::from(c[1] - a[1])
            > i128::from(b[1] - a[1]) * i128::from(c[0] - a[0])
    };
    let chain = |points: &mut dyn Iterator<Item = [i64; 2]>| {
        let mut out: Ring = Vec::new();
        for q in points {
            while out.len() > 1 && !left(out[out.len() - 2], out[out.len() - 1], q) {
                out.pop();
            }
            out.push(q);
        }
        out.pop();
        out
    };
    let mut out = chain(&mut p.iter().copied());
    out.extend(chain(&mut p.iter().rev().copied()));
    out
}

/// What a click at `p` (nm) takes on the `visible` layers, within `reach`
/// nm (#2016): the first of [`stack_at`].
pub fn pick(board: &Board, visible: &[String], p: [i64; 2], reach: i64) -> Option<String> {
    pick_on(board, visible, None, p, reach)
}

/// [`pick`], an owner on the `current` layer preferred over others of
/// its rank (ryueda 19.B): of two tracks one over the other, the current
/// layer's.
pub fn pick_on(
    board: &Board,
    visible: &[String],
    current: Option<&str>,
    p: [i64; 2],
    reach: i64,
) -> Option<String> {
    pick_kept(board, visible, current, p, reach, &|_| true)
}

/// [`pick_on`], owners of kinds `keep` refuses passed over: the
/// selection filter (ryueda 19.C). `keep` takes an owner's kind as the
/// scene writes it (`pad`, `track`, `via`, …).
pub fn pick_kept(
    board: &Board,
    visible: &[String],
    current: Option<&str>,
    p: [i64; 2],
    reach: i64,
    keep: &dyn Fn(&str) -> bool,
) -> Option<String> {
    stack(board, visible, current, p, reach, keep, true)
        .into_iter()
        .next()
}

/// Everything at `p`, in the order clicks take it (#2016):
///
/// 1. the pad, via or track under `p`;
/// 2. the part whose body holds it;
/// 3. a pad, via, track or a part's drawn line within `reach`;
/// 4. the pour, drawing, keepout, hole and outline.
///
/// Within one of these, by kind in that order, then the `current` layer's
/// first, then the nearest, then by reference. Only an owner's polygons on
/// a `visible` layer count, and a part's body while one of its layers is.
pub fn stack_at(
    board: &Board,
    visible: &[String],
    current: Option<&str>,
    p: [i64; 2],
    reach: i64,
    keep: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    stack(board, visible, current, p, reach, keep, false)
}

/// [`stack_at`], or with `first` only as far as something is found: a
/// pour's thousands of rings are measured only when nothing before it is
/// at `p`.
fn stack(
    board: &Board,
    visible: &[String],
    current: Option<&str>,
    p: [i64; 2],
    reach: i64,
    keep: &dyn Fn(&str) -> bool,
    first: bool,
) -> Vec<String> {
    const PART: usize = 3;
    let reach2 = (i128::from(reach) * i128::from(reach)) as f64;
    let near = |b: [i64; 4]| {
        p[0] >= b[0].saturating_sub(reach)
            && p[0] <= b[2].saturating_add(reach)
            && p[1] >= b[1].saturating_sub(reach)
            && p[1] <= b[3].saturating_add(reach)
    };
    let shown = |layer: &String| visible.iter().any(|v| v == layer);
    // An owner's box, when it has one, rules it out cheaply.
    let mut owners: Vec<(usize, &Owner)> = board
        .owners
        .values()
        .filter(|o| keep(&o.kind) && (o.bbox == [0; 4] || near(o.bbox)))
        .map(|o| (pick_rank(&o.kind), o))
        .collect();
    owners.sort_by_key(|(rank, _)| *rank);
    let distance2 = |o: &Owner| {
        let mut d = f64::INFINITY;
        for (_, polys) in o.layers.iter().filter(|(l, _)| shown(l)) {
            // A polygon whose outer ring's box is out of reach is.
            for poly in polys
                .iter()
                .filter(|poly| poly.first().is_some_and(|r| near(ring_box(r))))
            {
                d = d.min(polygon_distance2(poly, p));
            }
        }
        d
    };
    type Found<'a> = (usize, bool, f64, &'a str);
    let found = |rank: usize, o: &'_ Owner, d: f64| -> (usize, bool, f64) {
        (rank, current.is_some_and(|c| !o.layers.contains_key(c)), d)
    };
    let mut out: Vec<String> = Vec::new();
    let mut take = |mut group: Vec<Found<'_>>| -> bool {
        group.sort_by(|a, b| {
            (a.0, a.1)
                .cmp(&(b.0, b.1))
                .then(a.2.total_cmp(&b.2))
                .then(a.3.cmp(b.3))
        });
        for (_, _, _, r) in group {
            if !out.iter().any(|x| x == r) {
                out.push(r.to_owned());
            }
        }
        first && !out.is_empty()
    };
    let split = owners.partition_point(|(rank, _)| *rank <= PART);
    let (front, back) = owners.split_at(split);
    let (mut under, mut beside) = (Vec::new(), Vec::new());
    for (rank, o) in front {
        let d = distance2(o);
        if d > reach2 {
            continue;
        }
        let (r, off, d) = found(*rank, o, d);
        let at = (r, off, d, o.reference.as_str());
        if d == 0.0 && *rank < PART {
            under.push(at);
        } else {
            beside.push(at);
        }
    }
    if take(under) {
        return out;
    }
    let bodies = front
        .iter()
        .filter(|(rank, o)| {
            *rank == PART && o.layers.keys().any(shown) && {
                let b = body(o);
                b.len() > 2 && contains(&[b], p)
            }
        })
        .map(|(rank, o)| {
            let (r, off, d) = found(*rank, o, 0.0);
            (r, off, d, o.reference.as_str())
        })
        .collect();
    if take(bodies) || take(beside) {
        return out;
    }
    for group in back.chunk_by(|a, b| a.0 == b.0) {
        let g = group
            .iter()
            .filter_map(|(rank, o)| {
                let d = distance2(o);
                (d <= reach2).then(|| {
                    let (r, off, d) = found(*rank, o, d);
                    (r, off, d, o.reference.as_str())
                })
            })
            .collect();
        if take(g) {
            break;
        }
    }
    out
}

/// What a box `b` (`[x0, y0, x1, y1]`, nm) holds on the `visible` layers
/// (ryueda 19.C, Altium's rule): with `touching`, every owner whose
/// polygons meet it; else those wholly inside it. Owners of kinds `keep`
/// refuses are left out. By reference.
pub fn in_box(
    board: &Board,
    visible: &[String],
    keep: &dyn Fn(&str) -> bool,
    b: [i64; 4],
    touching: bool,
) -> Vec<String> {
    let meets = |r: [i64; 4]| r[0] <= b[2] && r[2] >= b[0] && r[1] <= b[3] && r[3] >= b[1];
    let mut out = Vec::new();
    for o in board.owners.values() {
        if !keep(&o.kind) || !meets(o.bbox) {
            continue;
        }
        let polys: Vec<&Vec<Ring>> = o
            .layers
            .iter()
            .filter(|(l, _)| visible.iter().any(|v| v == *l))
            .flat_map(|(_, ps)| ps.iter())
            .collect();
        if polys.is_empty() {
            continue;
        }
        let hit = if touching {
            polys.iter().any(|p| poly_meets_box(p, b))
        } else {
            polys.iter().all(|p| {
                p.iter()
                    .flatten()
                    .all(|q| q[0] >= b[0] && q[0] <= b[2] && q[1] >= b[1] && q[1] <= b[3])
            })
        };
        if hit {
            out.push(o.reference.clone());
        }
    }
    out
}

/// Whether a polygon (outer ring, then holes) meets a box: a point of
/// its inside the box, a corner of the box inside it, or an edge across
/// the box's. Exact (`i128`).
fn poly_meets_box(rings: &[Ring], b: [i64; 4]) -> bool {
    let inside_box = |q: &[i64; 2]| q[0] >= b[0] && q[0] <= b[2] && q[1] >= b[1] && q[1] <= b[3];
    if rings.iter().flatten().any(inside_box) {
        return true;
    }
    let corners = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]];
    if corners.iter().any(|c| contains(rings, *c)) {
        return true;
    }
    let sides = [
        (corners[0], corners[1]),
        (corners[1], corners[2]),
        (corners[2], corners[3]),
        (corners[3], corners[0]),
    ];
    rings.iter().any(|ring| {
        (0..ring.len()).any(|i| {
            let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
            sides.iter().any(|(a, c)| crosses(p, q, *a, *c))
        })
    })
}

/// Whether segments `p`–`q` and `a`–`c` meet (touching counts).
fn crosses(p: [i64; 2], q: [i64; 2], a: [i64; 2], c: [i64; 2]) -> bool {
    let orient = |o: [i64; 2], x: [i64; 2], y: [i64; 2]| -> i128 {
        let v = i128::from(x[0] - o[0]) * i128::from(y[1] - o[1])
            - i128::from(x[1] - o[1]) * i128::from(y[0] - o[0]);
        v.signum()
    };
    let on = |o: [i64; 2], x: [i64; 2], y: [i64; 2]| {
        y[0] >= o[0].min(x[0])
            && y[0] <= o[0].max(x[0])
            && y[1] >= o[1].min(x[1])
            && y[1] <= o[1].max(x[1])
    };
    let (d1, d2, d3, d4) = (
        orient(a, c, p),
        orient(a, c, q),
        orient(p, q, a),
        orient(p, q, c),
    );
    (d1 * d2 < 0 && d3 * d4 < 0)
        || (d1 == 0 && on(a, c, p))
        || (d2 == 0 && on(a, c, q))
        || (d3 == 0 && on(p, q, a))
        || (d4 == 0 && on(p, q, c))
}

/// A ring's box, `[x0, y0, x1, y1]`.
fn ring_box(r: &Ring) -> [i64; 4] {
    r.iter()
        .fold([i64::MAX, i64::MAX, i64::MIN, i64::MIN], |b, q| {
            [
                b[0].min(q[0]),
                b[1].min(q[1]),
                b[2].max(q[0]),
                b[3].max(q[1]),
            ]
        })
}

/// What Alt picks instead of `reference`: a pad's net, as
/// `<board>:net:<name>` (the name `board show --pads` gives, on the
/// pad's board, as `selection.set` takes it); anything else is itself.
pub fn alt_pick(board: &Board, reference: String) -> String {
    match board.owners.get(&reference) {
        Some(o) if o.kind == "pad" => match (&o.net, reference.split_once(':')) {
            (Some(n), Some((b, _))) => format!("{b}:net:{n}"),
            _ => reference,
        },
        _ => reference,
    }
}

/// A `nets` map of IDs to names (#1587): empty when absent, as from a
/// daemon that sends none.
pub fn names(v: &Value) -> BTreeMap<String, String> {
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, n)| Some((k.clone(), n.as_str()?.to_owned())))
        .collect()
}

/// A net as the window labels it (#1587): its name, and its ID beside it
/// when the two differ.
pub fn net_label(nets: &BTreeMap<String, String>, id: &str) -> String {
    match nets.get(id) {
        Some(n) if n != id => format!("{n} ({id})"),
        _ => id.to_owned(),
    }
}

/// The net a board reference names when it is `<board>:net:<name>`.
pub fn net_of(reference: &str) -> Option<&str> {
    reference.split_once(':')?.1.strip_prefix("net:")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn fixture(name: &str) -> Value {
        assert_eq!(name, "full");
        let square = json!([[[0, 0], [1000, 0], [1000, 1000], [0, 1000]]]);
        json!({
            "schema": 1, "board": "board/b", "id": "b", "name": "b", "revision": "r1",
            "background": [16, 20, 24], "copper": ["copper.top", "copper.bottom"],
            "bbox": [0, 0, 5000, 5000],
            "layers": [
                {"name": "copper.top", "side": "top", "colour": [200, 120, 40], "alpha": 200},
                {"name": "drill", "side": "both", "colour": [16, 20, 24], "alpha": 255, "cut": true}
            ],
            "owners": [
                {"ref": "b:R1", "kind": "part", "net": null, "bbox": [0, 0, 1000, 1000],
                 "hash": "h1", "layers": {"silk.top": [square]}},
                {"ref": "b:track/t2", "kind": "track", "net": "gnd", "bbox": [0, 0, 1000, 1000],
                 "hash": "h2", "layers": {"copper.top": [square]}},
                {"ref": "b:via/v1", "kind": "via", "net": "gnd", "bbox": [4000, 4000, 5000, 5000],
                 "hash": "h3", "layers": {"copper.top": [[[[4000, 4000], [5000, 4000], [5000, 5000]],
                                                        [[4400, 4400], [4600, 4400], [4600, 4600]]]],
                                         "drill": [square]}}
            ],
            "ratsnest": [{"net": "gnd", "a": "b:R1.1", "a_at": [1, 2], "b": "b:via/v1", "b_at": [3, 4],
                          "distance_nm": 3}],
            "findings": [{"id": "f1", "code": "board_clearance", "severity": "error",
                          "refs": ["b:track/t2", "b:via/v1"], "message": "too close",
                          "at": [500, 600], "waived": false}],
            "unplaced": ["b:C1"], "errors": 1, "warnings": 0
        })
    }

    #[test]
    fn a_findings_rule_is_read_when_the_scene_gives_one() {
        let with = parse_finding(&json!({"id": "f", "code": "drc_clearance", "rule": "board"}));
        assert_eq!(with.rule, Some(json!("board")));
        let without = parse_finding(&json!({"id": "f", "code": "drc_clearance"}));
        assert_eq!(without.rule, None);
    }

    /// Ryueda 16.H: the scene's lint read, and a check's delta applied to
    /// its score and findings, DRC's left alone.
    #[test]
    fn a_boards_lint_is_read_and_moves_with_a_check() {
        let mut v = fixture("full");
        assert_eq!(
            Board::from_json(&v).unwrap().lint,
            None,
            "an older daemon's"
        );
        let f = |id: &str, code: &str| {
            json!({"id": id, "code": code, "severity": "warning", "refs": ["b:R1"],
                   "message": "m", "points": 3, "at": [500, 500]})
        };
        v["lint"] = json!({"score": 91, "findings": [f("l1", "pcb_jog"), f("l2", "pcb_bends")]});
        let mut b = Board::from_json(&v).unwrap();
        let l = b.lint.as_ref().unwrap();
        assert_eq!((l.score, l.findings[0].code.as_str()), (91, "pcb_jog"));
        assert_eq!(
            b.finding_box(&l.findings[0]).unwrap()[0],
            500 - FRAME_MARGIN
        );
        b.linted(
            &json!({"score": 78, "delta": -13, "added": [f("l3", "pcb_detour")],
                         "removed": ["l1"]}),
        );
        let l = b.lint.as_ref().unwrap();
        let ids: Vec<&str> = l.findings.iter().map(|f| f.id.as_str()).collect();
        assert_eq!((l.score, ids), (78, vec!["l2", "l3"]));
        assert_eq!(b.findings.len(), 1);
        b.linted(&Value::Null);
        assert_eq!(b.lint.as_ref().unwrap().score, 78);
    }

    #[test]
    fn a_whole_answer_is_read() {
        let b = Board::from_json(&fixture("full")).unwrap();
        assert_eq!(b.revision, "r1");
        assert_eq!(b.background, [16, 20, 24]);
        assert_eq!(b.bbox, [0, 0, 5000, 5000]);
        assert_eq!(b.layers.len(), 2);
        assert!(b.layers[1].cut && !b.layers[0].cut);
        assert_eq!(b.layers[0].alpha, 200);
        let via = &b.owners["b:via/v1"];
        assert_eq!(via.kind, "via");
        assert_eq!(via.net.as_deref(), Some("gnd"));
        assert_eq!(via.layers["copper.top"][0].len(), 2, "outer and one hole");
        assert_eq!(b.owners["b:R1"].net, None);
        assert_eq!(b.ratsnest[0].a, [1, 2]);
        assert_eq!(b.ratsnest[0].b, [3, 4]);
        assert_eq!(b.findings[0].at, Some([500, 600]));
        assert_eq!(b.unplaced, ["b:C1"]);
        assert_eq!(b.have(), ["h1", "h2", "h3"]);
    }

    /// #2090: a `board.checked` delta's findings take the places the next
    /// scene gives them (the daemon's `drc::sort`: by code, then
    /// references), so the Findings tile's rows don't move between the two
    /// answers and a Show clicked in between is the one meant.
    #[test]
    fn a_delta_lists_its_findings_as_the_next_scene_will() {
        let f = |id: &str, code: &str, refs: &[&str]| {
            json!({"id": id, "code": code, "severity": "error", "message": "",
                   "refs": refs, "at": null, "waived": false})
        };
        let mut b = Board::from_json(&fixture("full")).unwrap();
        // The scene before: the daemon's order.
        *b.findings = each(
            &json!([
                f("v1", "drc_via_in_pad", &["b:U1/9", "b:via/a"]),
                f("v2", "drc_via_in_pad", &["b:U1/9", "b:via/b"]),
                f("s1", "net_short", &["b:C7/1", "b:R8/1"]),
            ]),
            parse_finding,
        );
        b.checked(&json!({
            "added": [
                f("o1", "net_open", &["b:C7/2", "b:U1/8"]),
                f("c1", "drc_courtyard_overlap", &["b:C7", "b:R8"]),
                f("v0", "drc_via_in_pad", &["b:U1/9", "b:via/0"]),
            ],
            "removed": ["v2"]
        }));
        // The next scene's order for the same set.
        let ids: Vec<&str> = b.findings.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["c1", "v0", "v1", "o1", "s1"]);
    }

    #[test]
    fn a_lean_answer_keeps_the_owners_the_window_has() {
        let full = Board::from_json(&fixture("full")).unwrap();
        assert_eq!(full.owners.len(), 3);
        let lean = json!({
            "id": "b", "name": "b", "revision": "r2", "background": [16,20,24], "copper": ["copper.top","copper.bottom"],
            "bbox": [0,0,10,10], "layers": [], "ratsnest": [], "findings": [], "unplaced": [], "errors": 0, "warnings": 0,
            "owners": [{"ref": "b:R1", "hash": "h1"}, {"ref": "b:track/t2", "kind": "track", "net": "gnd",
                        "bbox": [0,0,1,1], "hash": "h9", "layers": {"copper.top": [[[[0,0],[1,0],[1,1]]]]}}]
        });
        let next = full.merged(&lean).unwrap();
        assert_eq!(next.owners.len(), 2, "b:via/v1 dropped");
        assert_eq!(next.owners["b:R1"], full.owners["b:R1"]);
        assert_eq!(next.owners["b:track/t2"].hash, "h9");
        assert!(
            full.merged(&json!({"owners": [{"ref": "b:R1", "hash": "other"}]}))
                .is_err(),
            "a hash the window doesn't hold is a fault: ask again whole"
        );
    }

    /// [`fixture`]'s answer as `planes: binary` would give it: each
    /// owner's layers named, their polygons in `bytes` (ryueda's encoder).
    fn binary(v: &Value) -> (Value, Vec<u8>) {
        let mut v = v.clone();
        let mut bytes = Vec::new();
        for o in v["owners"].as_array_mut().unwrap() {
            let Some(layers) = o.get("layers").and_then(Value::as_object).cloned() else {
                continue;
            };
            for polys in layers.values() {
                let polys: Vec<Vec<Ring>> = serde_json::from_value(polys.clone()).unwrap();
                ryueda::board::scene::encode_polygons(&mut bytes, &polys);
            }
            o["layers"] = json!(layers.keys().collect::<Vec<_>>());
        }
        v["binary"] = json!({"encoding": PLANES, "length": bytes.len()});
        (v, bytes)
    }

    #[test]
    fn binary_planes_read_as_the_json_ones() {
        let whole = fixture("full");
        let (head, bytes) = binary(&whole);
        let b = Board::default().merged_with(&head, Some(&bytes)).unwrap();
        assert_eq!(b, Board::from_json(&whole).unwrap());
        assert!(Board::from_json(&head).is_err(), "no bytes");
        assert!(
            Board::default()
                .merged_with(&head, Some(&bytes[..bytes.len() - 1]))
                .is_err(),
            "the planes end early"
        );
        let mut more = bytes.clone();
        more.push(0);
        assert!(
            Board::default().merged_with(&head, Some(&more)).is_err(),
            "bytes left over"
        );
    }

    #[test]
    fn planes_bytes_by_hand() {
        // One owner, two layers: a triangle (1,-1), (65,-1), (0,0) on a,
        // nothing on b.
        let head = json!({"owners": [{"ref": "r", "hash": "h", "layers": ["a", "b"]}],
                          "binary": {"encoding": PLANES, "length": 12}});
        let bytes = [1, 1, 3, 2, 1, 128, 1, 0, 129, 1, 2, 0];
        let b = Board::default().merged_with(&head, Some(&bytes)).unwrap();
        let o = &b.owners["r"];
        assert_eq!(o.layers["a"], vec![vec![vec![[1, -1], [65, -1], [0, 0]]]]);
        assert!(o.layers["b"].is_empty());
        // A count past the end is refused before anything is allocated.
        let huge = [0xff, 0xff, 0xff, 0xff, 0x0f];
        let one = json!({"owners": [{"ref": "r", "hash": "h", "layers": ["a"]}],
                         "binary": {"encoding": PLANES, "length": 5}});
        assert!(Board::default().merged_with(&one, Some(&huge)).is_err());
        let other = json!({"owners": [], "binary": {"encoding": "x.1", "length": 0}});
        assert!(Board::default().merged_with(&other, Some(&[])).is_err());
    }

    #[test]
    fn an_answer_since_the_token_changes_only_what_it_names() {
        let mut v = fixture("full");
        v["token"] = json!("t1");
        let held = Board::from_json(&v).unwrap();
        assert_eq!(held.token.as_deref(), Some("t1"));
        let delta = json!({
            "id": "b", "name": "b", "revision": "r2", "token": "t2", "since": "t1",
            "background": [16,20,24], "copper": ["copper.top","copper.bottom"], "bbox": [0,0,10,10],
            "layers": [], "ratsnest": [], "findings": [], "unplaced": [],
            "owners": [{"ref": "b:track/t2", "kind": "track", "net": "gnd", "bbox": [0,0,1,1], "hash": "h9",
                        "layers": {"copper.top": [[[[0,0],[1,0],[1,1]]]]}},
                       {"ref": "b:track/t3", "kind": "track", "net": "gnd", "bbox": [0,0,1,1], "hash": "h8",
                        "layers": {"copper.top": [[[[0,0],[2,0],[2,2]]]]}}],
            "removed": ["b:via/v1"]
        });
        let (head, bytes) = binary(&delta);
        for next in [
            held.merged(&delta).unwrap(),
            held.merged_with(&head, Some(&bytes)).unwrap(),
        ] {
            assert_eq!(next.token.as_deref(), Some("t2"));
            assert_eq!(next.revision, "r2");
            assert_eq!(
                next.owners.keys().collect::<Vec<_>>(),
                ["b:R1", "b:track/t2", "b:track/t3"]
            );
            assert_eq!(next.owners["b:R1"], held.owners["b:R1"], "unchanged, kept");
            assert_eq!(next.owners["b:track/t2"].hash, "h9");
            assert_eq!(next.bbox, [0, 0, 10, 10], "overlays whole");
        }
        // A delta since another token, or without removed, is refused.
        let mut other = delta.clone();
        other["since"] = json!("t0");
        assert!(held.merged(&other).is_err());
        let mut bare = delta.clone();
        bare.as_object_mut().unwrap().remove("removed");
        assert!(held.merged(&bare).is_err());
        // A whole answer replaces what is held.
        let mut whole = fixture("full");
        whole["whole"] = json!(true);
        whole["token"] = json!("t3");
        whole["owners"].as_array_mut().unwrap().truncate(1);
        let w = held.merged(&whole).unwrap();
        assert_eq!(w.owners.keys().collect::<Vec<_>>(), ["b:R1"]);
        assert_eq!(w.token.as_deref(), Some("t3"));
    }

    #[test]
    fn an_answer_without_ref_or_hash_is_refused() {
        assert!(Board::from_json(&json!({"owners": [{"hash": "h"}]})).is_err());
        assert!(Board::from_json(&json!({"owners": [{"ref": "b:R1", "layers": {}}]})).is_err());
        assert!(Board::from_json(&json!({})).is_err());
        let empty = Board::from_json(&json!({"owners": [], "bbox": null})).unwrap();
        assert_eq!(empty.bbox, [0, 0, 0, 0]);
    }

    fn owner(reference: &str, layer: &str, polys: Vec<Vec<Ring>>) -> Owner {
        Owner {
            reference: reference.into(),
            kind: "zone".into(),
            net: None,
            bbox: [0; 4],
            hash: "h".into(),
            layers: Arc::new([(layer.to_string(), polys)].into()),
        }
    }

    /// A 10 mm square with a 4 mm hole in its middle, the same on
    /// `copper.top` (orange) and `copper.bottom` (blue), on `board
    /// render`'s background: the GPU pass's fixture.
    pub(crate) fn square_with_hole_on_two_layers() -> Board {
        let sq = |a: i64, b: i64| vec![[a, a], [b, a], [b, b], [a, b]];
        let mut hole = sq(4_000_000, 6_000_000);
        hole.reverse();
        let ring = vec![vec![sq(0, 10_000_000), hole]];
        let o = Owner {
            reference: "b:pour/p".into(),
            kind: "pour".into(),
            net: Some("gnd".into()),
            bbox: [0, 0, 10_000_000, 10_000_000],
            hash: "h".into(),
            layers: Arc::new(
                [
                    ("copper.top".to_string(), ring.clone()),
                    ("copper.bottom".to_string(), ring),
                ]
                .into(),
            ),
        };
        let layer = |name: &str, side: &str, colour, alpha| Layer {
            name: name.into(),
            side: side.into(),
            colour,
            alpha,
            cut: false,
        };
        Board {
            id: "b".into(),
            name: "b".into(),
            revision: "r1".into(),
            background: [16, 20, 24],
            copper: vec!["copper.top".into(), "copper.bottom".into()],
            bbox: [0, 0, 10_000_000, 10_000_000],
            layers: vec![
                layer("copper.top", "top", [200, 130, 50], 230),
                layer("copper.bottom", "bottom", [70, 130, 210], 230),
            ],
            owners: [(o.reference.clone(), o)].into(),
            ..Default::default()
        }
    }

    /// Strictly inside a triangle of either winding.
    fn inside_tri(t: [[f32; 2]; 3], p: [f32; 2]) -> bool {
        let side = |a: [f32; 2], b: [f32; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
        s.iter().all(|v| *v > 0.0) || s.iter().all(|v| *v < 0.0)
    }

    #[test]
    fn a_square_with_a_hole_fans_to_a_winding_of_one_inside_only() {
        let sq = |a: i64, b: i64| vec![[a, a], [b, a], [b, b], [a, b]];
        // The hole given counter-clockwise, as the outer ring: the cut
        // orients it.
        let o = owner(
            "b:pour/p",
            "copper.top",
            vec![vec![sq(0, 10_000_000), sq(4_000_000, 6_000_000)]],
        );
        let board = Board {
            bbox: [0, 0, 10_000_000, 10_000_000],
            owners: [(o.reference.clone(), o)].into(),
            ..Default::default()
        };
        let cut = Cut::of(&board);
        let tris = cut.layer("copper.top").unwrap();
        let winds = |x: f32, y: f32| winding(tris, [x, y]);
        // Off the rays from the anchors, (-5, -5) and the hole's (-1, -1),
        // through their rings' points, which are the fans' own edges.
        for (x, y) in [(-3.0, -1.0), (-1.0, -3.0), (4.0, 2.5), (2.5, 4.5)] {
            assert_eq!(winds(x, y), 1, "inside the ring at ({x}, {y})");
        }
        for (x, y) in [(0.5, -0.3), (-0.5, 0.7), (0.9, 0.2), (-0.4, -0.7)] {
            assert_eq!(winds(x, y), 0, "inside the hole at ({x}, {y})");
        }
        for (x, y) in [(9.0, 8.0), (-6.0, 0.5), (5.5, -2.0)] {
            assert_eq!(winds(x, y), 0, "outside at ({x}, {y})");
        }
        assert_eq!(cut.range("copper.top", "b:pour/p"), Some(0..tris.len()));
    }

    /// The signed count of `fans`' triangles over `p`: counter-clockwise
    /// ones +1, clockwise ones -1 (the stencil's Increment and Decrement).
    fn winding(fans: &Fans, p: [f32; 2]) -> i32 {
        fans.triangles()
            .filter(|t| inside_tri(*t, p))
            .map(|t| {
                let c = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                    - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0]);
                if c > 0.0 { 1 } else { -1 }
            })
            .sum()
    }

    #[test]
    fn overlapping_owners_on_one_layer_wind_as_their_union() {
        let sq = |a: i64, b: i64| vec![[a, a], [b, a], [b, b], [a, b]];
        // A pad (0 to 4 mm), and a track (2 to 6 mm) over it given
        // clockwise; and one part's two crossing strokes.
        let mut track = sq(2_000_000, 6_000_000);
        track.reverse();
        let pad = owner("b:R1/1", "copper.top", vec![vec![sq(0, 4_000_000)]]);
        let t = owner("b:track/t", "copper.top", vec![vec![track]]);
        let board = Board {
            bbox: [0, 0, 6_000_000, 6_000_000],
            owners: [(pad.reference.clone(), pad), (t.reference.clone(), t)].into(),
            ..Default::default()
        };
        let cut = Cut::of(&board);
        let tris = cut.layer("copper.top").unwrap();
        // The centre is (3, 3): mm from it.
        let w = |x: f32, y: f32| winding(tris, [x - 3.0, y - 3.0]);
        assert_eq!(w(1.1, 0.9), 1, "the pad alone");
        assert_eq!(w(5.1, 4.9), 1, "the track alone");
        assert_eq!(w(3.1, 2.9), 2, "both: nonzero, painted");
        assert_eq!(w(0.9, 5.1), 0, "neither");
    }

    #[test]
    fn a_cut_updated_from_the_last_equals_a_new_one() {
        let sq = |a: i64, b: i64| vec![[a, a], [b, a], [b, b], [a, b]];
        let mut kept = owner("b:pour/p", "copper.top", vec![vec![sq(0, 10_000_000)]]);
        kept.hash = "p".into();
        let mut moved = owner(
            "b:track/t",
            "copper.top",
            vec![vec![sq(1_000_000, 2_000_000)]],
        );
        moved.hash = "t1".into();
        let mut gone = owner(
            "b:via/v",
            "copper.bottom",
            vec![vec![sq(3_000_000, 4_000_000)]],
        );
        gone.hash = "v".into();
        let mut silk = owner("b:R9", "silk.top", vec![vec![sq(8_000_000, 9_000_000)]]);
        silk.hash = "s".into();
        let mut silk2 = owner("b:R8", "silk.top", vec![vec![sq(7_000_000, 9_000_000)]]);
        silk2.hash = "s2".into();
        let before = Board {
            revision: "r1".into(),
            bbox: [0, 0, 10_000_000, 10_000_000],
            owners: [&kept, &moved, &gone, &silk, &silk2]
                .into_iter()
                .map(|o| (o.reference.clone(), o.clone()))
                .collect(),
            ..Default::default()
        };
        let cut = Cut::of(&before);
        let mut after = before.clone();
        after.revision = "r2".into();
        after.owners.remove("b:via/v");
        let mut t = owner(
            "b:track/t",
            "copper.top",
            vec![
                vec![sq(1_000_000, 3_000_000)],
                vec![sq(5_000_000, 6_000_000)],
            ],
        );
        t.hash = "t2".into();
        after.owners.insert(t.reference.clone(), t);
        let mut added = owner("b:R1/1", "copper.top", vec![vec![sq(7_000_000, 8_000_000)]]);
        added.hash = "r".into();
        after.owners.insert(added.reference.clone(), added);
        // The pour's polygons changed under the same hash: kept, so the
        // copy (and not a new fan) is what the updated cut holds.
        let mut stale = after.clone();
        stale.owners.get_mut("b:pour/p").unwrap().layers =
            Arc::new([("copper.top".to_string(), vec![vec![sq(0, 1)]])].into());
        let updated = cut.updated(&before, &stale);
        let fresh = Cut::of(&after);
        assert_eq!(updated.revision, "r2");
        assert_eq!(
            updated.layers.keys().collect::<Vec<_>>(),
            ["copper.top", "silk.top"]
        );
        for (l, f) in &fresh.layers {
            assert_eq!(updated.layers[l].vertices, f.vertices, "{l}");
            assert_eq!(updated.layers[l].owners, f.owners, "{l}");
        }
        // A layer none of whose owners changed is the held one, shared.
        assert!(Arc::ptr_eq(
            &updated.layers["silk.top"],
            &cut.layers["silk.top"]
        ));
        assert!(!Arc::ptr_eq(
            &updated.layers["copper.top"],
            &cut.layers["copper.top"]
        ));
        // One of its owners gone and none changed, it is cut again.
        let mut fewer = after.clone();
        fewer.owners.remove("b:R9");
        let again = cut.updated(&before, &fewer);
        assert_eq!(
            again.layers["silk.top"].vertices,
            Cut::of(&fewer).layers["silk.top"].vertices
        );
        assert_eq!(
            again.layers["silk.top"].owners,
            Cut::of(&fewer).layers["silk.top"].owners
        );
        // Another revision's cut, or a moved centre, is cut anew.
        let mut wider = after.clone();
        wider.bbox = [0, 0, 20_000_000, 10_000_000];
        assert_eq!(
            cut.updated(&before, &wider).layers["copper.top"].vertices,
            Cut::of(&wider).layers["copper.top"].vertices
        );
        let mut other = before.clone();
        other.revision = "r0".into();
        assert_eq!(
            cut.updated(&other, &stale).layers["copper.top"].vertices,
            Cut::of(&stale).layers["copper.top"].vertices
        );
    }

    /// Four copper layers, both sides' masks and silks, the drill and
    /// the outline, in `board render`'s order, as an answer lists them.
    fn four_layer_fixture() -> Board {
        let names = [
            ("copper.top", "top"),
            ("copper.in1", "both"),
            ("copper.in2", "both"),
            ("copper.bottom", "bottom"),
            ("mask.top", "top"),
            ("mask.bottom", "bottom"),
            ("silk.top", "top"),
            ("silk.bottom", "bottom"),
            ("drill", "both"),
            ("outline", "both"),
        ];
        Board {
            copper: names[..4].iter().map(|n| n.0.to_string()).collect(),
            layers: names
                .iter()
                .map(|(name, side)| Layer {
                    name: (*name).into(),
                    side: (*side).into(),
                    colour: [1, 2, 3],
                    alpha: 255,
                    cut: *name == "drill",
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_current_layer_draws_last_and_single_layer_mode_dims_or_hides_the_rest() {
        let b = four_layer_fixture();
        let drawn = |l: &Layers, s| {
            l.drawn(&b, s, &Looks::default())
                .iter()
                .map(|(x, _, a)| (x.name.clone(), *a))
                .collect::<Vec<_>>()
        };
        let names = |l: &Layers, s| drawn(l, s).into_iter().map(|x| x.0).collect::<Vec<_>>();
        let mut l = Layers::preset(Preset::Copper);
        // The side's outer copper layer is current until one is chosen.
        assert_eq!(l.current(&b, Side::Top), Some("copper.top"));
        assert_eq!(l.current(&b, Side::Bottom), Some("copper.bottom"));
        l.step(&b, Side::Top, 1);
        assert_eq!(l.current(&b, Side::Top), Some("copper.in1"));
        assert_eq!(
            names(&l, Side::Top),
            [
                "copper.bottom",
                "copper.in2",
                "copper.top",
                "copper.in1",
                "drill",
                "outline"
            ],
            "the current layer last, but for the drill and outline over it"
        );
        // With every layer, the current one is over the other copper but
        // under the mask and silk; in single-layer mode over them too.
        let mut all = Layers {
            current: Some("copper.in1".into()),
            ..Layers::default()
        };
        assert_eq!(
            names(&all, Side::Top),
            [
                "copper.bottom",
                "copper.in2",
                "copper.top",
                "copper.in1",
                "mask.bottom",
                "mask.top",
                "silk.bottom",
                "silk.top",
                "drill",
                "outline"
            ]
        );
        all.single = Single::Dim;
        assert_eq!(
            names(&all, Side::Top)[6..],
            ["silk.top", "copper.in1", "drill", "outline"]
        );
        // Stepping goes round the stack both ways.
        l.step(&b, Side::Top, -2);
        assert_eq!(l.current(&b, Side::Top), Some("copper.bottom"));
        l.step(&b, Side::Top, 1);
        assert_eq!(l.current(&b, Side::Top), Some("copper.top"));
        l.step(&b, Side::Top, 1);
        // Dimmed: the others at a quarter of their alpha.
        l.single = l.single.next();
        assert_eq!(l.single, Single::Dim);
        let d = drawn(&l, Side::Top);
        assert_eq!(d.iter().find(|x| x.0 == "copper.in1").unwrap().1, 255);
        assert_eq!(d.iter().find(|x| x.0 == "copper.top").unwrap().1, 64);
        assert_eq!(d.iter().find(|x| x.0 == "drill").unwrap().1, 255);
        // Hidden: the current layer, the drill and the outline alone,
        // whatever the preset hides.
        l.single = l.single.next();
        assert_eq!(l.single, Single::Hide);
        let mut side = Layers::preset(Preset::Side);
        side.single = Single::Hide;
        side.current = Some("copper.in2".into());
        side.hide("drill");
        assert_eq!(names(&side, Side::Top), ["copper.in2", "drill", "outline"]);
        assert_eq!(names(&l, Side::Top), ["copper.in1", "drill", "outline"]);
        // A preset chosen keeps the current layer and the mode.
        l.choose(Preset::All);
        assert_eq!(
            (l.current(&b, Side::Top), l.single),
            (Some("copper.in1"), Single::Hide)
        );
        assert_eq!(l.single.next(), Single::Off);
        // A current layer the board lacks falls back to the side's.
        l.current = Some("copper.in7".into());
        assert_eq!(l.current(&b, Side::Top), Some("copper.top"));
    }

    #[test]
    fn a_persons_looks_recolour_layers_by_name_or_kind_and_read_back() {
        let b = four_layer_fixture();
        let looks = Looks::from_json(&serde_json::json!({
            "copper": {"colour": "#102030"},
            "copper.in1": {"colour": "#5ab45a", "alpha": 128, "outlined": true},
            "silk": {"alpha": 0},
            "nonsense": 3,
        }));
        assert_eq!(looks.of("copper.in1").colour, Some([0x5a, 0xb4, 0x5a]));
        assert_eq!(
            looks.of("copper.top").colour,
            Some([0x10, 0x20, 0x30]),
            "by kind"
        );
        assert!(looks.of("copper.in1").outlined && !looks.of("copper.top").outlined);
        assert_eq!(looks.of("mask.top"), Look::default());
        assert_eq!(Looks::from_json(&looks.to_json()), looks, "read back");
        let l = Layers {
            current: Some("copper.in1".into()),
            single: Single::Dim,
            ..Layers::default()
        };
        let d = l.drawn(&b, Side::Top, &looks);
        let get = |n: &str| d.iter().find(|x| x.0.name == n).map(|x| (x.1, x.2));
        assert_eq!(
            get("copper.in1"),
            Some(([0x5a, 0xb4, 0x5a], 128)),
            "its own alpha"
        );
        assert_eq!(get("copper.top"), Some(([0x10, 0x20, 0x30], 64)), "dimmed");
        assert_eq!(
            get("silk.top"),
            Some(([1, 2, 3], 0)),
            "a person's alpha, dimmed"
        );
        // A look set, then unset back to the answer's.
        let mut looks = looks;
        looks.set(
            "mask",
            Look {
                alpha: Some(10),
                ..Look::default()
            },
        );
        assert_eq!(looks.of("mask.bottom").alpha, Some(10));
        looks.set("mask", Look::default());
        assert!(!looks.to_json().as_object().unwrap().contains_key("mask"));
    }

    #[test]
    fn edges_outlined_pours_and_the_current_layers_holes_are_drawn_as_asked() {
        let mut b = pad_in_pour_fixture();
        let sq = |x0: i64, y0: i64, x1: i64, y1: i64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let owner = |r: &str, kind: &str, layers: &[(&str, Vec<[i64; 2]>)]| Owner {
            reference: r.into(),
            kind: kind.into(),
            net: None,
            bbox: [0, 0, 10_000_000, 10_000_000],
            hash: r.into(),
            layers: Arc::new(
                layers
                    .iter()
                    .map(|(l, ring)| ((*l).to_string(), vec![vec![ring.clone()]]))
                    .collect(),
            ),
        };
        // A via on top (blind), a pad on the bottom with its hole, and an
        // unplated hole.
        let small = sq(7_000_000, 7_000_000, 7_400_000, 7_400_000);
        for o in [
            owner(
                "b:via/v",
                "via",
                &[
                    ("copper.top", sq(6_900_000, 6_900_000, 7_500_000, 7_500_000)),
                    ("drill", small.clone()),
                ],
            ),
            owner(
                "b:J1/1",
                "pad",
                &[
                    (
                        "copper.bottom",
                        sq(1_000_000, 8_000_000, 2_000_000, 9_000_000),
                    ),
                    ("drill", small.clone()),
                ],
            ),
            owner("b:hole/h", "hole", &[("drill", small)]),
        ] {
            b.owners.insert(o.reference.clone(), o);
        }
        b.copper = vec!["copper.top".into(), "copper.bottom".into()];
        let layer = |name: &str, cut: bool| Layer {
            name: name.into(),
            side: "both".into(),
            colour: [200, 130, 50],
            alpha: 230,
            cut,
        };
        b.layers = vec![
            layer("copper.top", false),
            layer("copper.bottom", false),
            layer("drill", true),
            layer("outline", false),
        ];
        let cut = Cut::of(&b);
        let looks = Looks::from_json(&serde_json::json!({"copper.top": {"outlined": true}}));
        let l = Layers {
            single: Single::Dim,
            ..Layers::default()
        };
        let mut strokes = Strokes::default();
        let d = l.frame(&b, Side::Top, &looks, &cut, &mut strokes);
        let names: Vec<&str> = d.layers.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(
            names,
            [
                "copper.bottom",
                "copper.top",
                "copper.top:pours",
                "copper.top:edge",
                "drill",
                "outline"
            ]
        );
        let edge = d.layers.iter().find(|x| x.0 == "copper.top:edge").unwrap();
        assert_eq!((edge.1, edge.2), ([227, 192, 152], 255), "lighter, opaque");
        // The pour isn't filled, and is outlined.
        let top = cut.layer("copper.top").unwrap();
        let pour = top.owners["b:pour/p"].clone();
        let filled: usize = d.only["copper.top"].iter().map(|r| r.len()).sum();
        assert_eq!(filled, top.len() - pour.len());
        let fans = |n: &str| d.extra.iter().find(|(x, _)| x == n).unwrap().1.clone();
        assert_eq!(
            fans("copper.top:pours").owners.keys().collect::<Vec<_>>(),
            ["b:pour/p"]
        );
        assert_eq!(
            fans("copper.top:edge").owners.keys().collect::<Vec<_>>(),
            ["b:R1/1", "b:via/v"]
        );
        // Only the holes that reach the current layer cut it.
        let drill = cut.layer("drill").unwrap();
        let cuts: usize = d.only["drill"].iter().map(|r| r.len()).sum();
        assert_eq!(cuts, drill.len() - drill.owners["b:J1/1"].len());
        // Cut once while the layer's fans are the same.
        let again = l.frame(&b, Side::Top, &looks, &cut, &mut strokes);
        assert!(Arc::ptr_eq(&again.extra[0].1, &d.extra[0].1));
        // Off: every hole, nothing left out but the outlined pour.
        let off = Layers::default().frame(&b, Side::Top, &looks, &cut, &mut strokes);
        assert!(!off.only.contains_key("drill"));
    }

    #[test]
    fn the_side_preset_shows_that_sides_layers_and_the_near_side_draws_last() {
        let b = four_layer_fixture();
        let names = |l: &Layers, s| {
            l.visible(&b, s)
                .iter()
                .map(|x| x.name.clone())
                .collect::<Vec<_>>()
        };
        let mut side = Layers::preset(Preset::Side);
        assert_eq!(
            names(&side, Side::Top),
            ["copper.top", "mask.top", "silk.top", "drill", "outline"]
        );
        assert_eq!(
            names(&side, Side::Bottom),
            [
                "copper.bottom",
                "mask.bottom",
                "silk.bottom",
                "drill",
                "outline"
            ]
        );
        let copper = Layers::preset(Preset::Copper);
        assert_eq!(
            names(&copper, Side::Top),
            [
                "copper.bottom",
                "copper.in2",
                "copper.in1",
                "copper.top",
                "drill",
                "outline"
            ]
        );
        assert_eq!(
            names(&copper, Side::Bottom),
            [
                "copper.top",
                "copper.in1",
                "copper.in2",
                "copper.bottom",
                "drill",
                "outline"
            ]
        );
        side.hide("drill");
        assert!(!names(&side, Side::Top).contains(&"drill".to_string()));
    }

    #[test]
    fn all_keeps_render_order_by_kind_far_side_first_and_a_layer_can_come_back() {
        let b = four_layer_fixture();
        let names = |l: &Layers, s| {
            l.visible(&b, s)
                .iter()
                .map(|x| x.name.clone())
                .collect::<Vec<_>>()
        };
        let all = Layers::default();
        assert_eq!(all.preset, Preset::All);
        assert_eq!(
            names(&all, Side::Top),
            [
                "copper.bottom",
                "copper.in2",
                "copper.in1",
                "copper.top",
                "mask.bottom",
                "mask.top",
                "silk.bottom",
                "silk.top",
                "drill",
                "outline"
            ]
        );
        let mut side = Layers::preset(Preset::Side);
        let top = b.layers.iter().find(|l| l.name == "mask.top").unwrap();
        let bottom = b.layers.iter().find(|l| l.name == "silk.bottom").unwrap();
        assert!(side.shows(top, Side::Top));
        side.set("mask.top", false);
        assert!(!side.shows(top, Side::Top));
        side.set("mask.top", true);
        side.set("silk.bottom", true);
        assert!(side.shows(top, Side::Top) && side.shows(bottom, Side::Top));
        assert_eq!(
            names(&side, Side::Top),
            [
                "copper.top",
                "mask.top",
                "silk.bottom",
                "silk.top",
                "drill",
                "outline"
            ]
        );
        // A preset starts afresh.
        side.choose(Preset::Side);
        assert!(!side.shows(bottom, Side::Top));
    }

    /// A 10 mm pour on `copper.top` with a 2 mm hole round (5, 5) mm, and
    /// a 1 mm pad of R1 at (2, 2) mm on it; `silk.top` is a layer too.
    pub(crate) fn pad_in_pour_fixture() -> Board {
        let sq = |x0: i64, y0: i64, x1: i64, y1: i64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let mut hole = sq(4_000_000, 4_000_000, 6_000_000, 6_000_000);
        hole.reverse();
        let pour = Owner {
            reference: "b:pour/p".into(),
            kind: "pour".into(),
            net: Some("gnd".into()),
            bbox: [0, 0, 10_000_000, 10_000_000],
            hash: "h1".into(),
            layers: Arc::new(
                [(
                    "copper.top".to_string(),
                    vec![vec![sq(0, 0, 10_000_000, 10_000_000), hole]],
                )]
                .into(),
            ),
        };
        let pad = Owner {
            reference: "b:R1/1".into(),
            kind: "pad".into(),
            net: Some("gnd".into()),
            bbox: [1_500_000, 1_500_000, 2_500_000, 2_500_000],
            hash: "h2".into(),
            layers: Arc::new(
                [(
                    "copper.top".to_string(),
                    vec![vec![sq(1_500_000, 1_500_000, 2_500_000, 2_500_000)]],
                )]
                .into(),
            ),
        };
        let layer = |name: &str| Layer {
            name: name.into(),
            side: "top".into(),
            colour: [1, 2, 3],
            alpha: 255,
            cut: false,
        };
        Board {
            id: "b".into(),
            bbox: [0, 0, 10_000_000, 10_000_000],
            layers: vec![layer("copper.top"), layer("silk.top")],
            owners: [(pour.reference.clone(), pour), (pad.reference.clone(), pad)].into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_pick_prefers_the_current_layers_owner_at_equal_rank() {
        let sq = vec![
            [0, 0],
            [2_000_000, 0],
            [2_000_000, 2_000_000],
            [0, 2_000_000],
        ];
        let track = |r: &str, layer: &str| Owner {
            reference: r.into(),
            kind: "track".into(),
            net: None,
            bbox: [0, 0, 2_000_000, 2_000_000],
            hash: r.into(),
            layers: Arc::new([(layer.to_string(), vec![vec![sq.clone()]])].into()),
        };
        let mut b = Board {
            id: "b".into(),
            ..Default::default()
        };
        for o in [
            track("b:track/a", "copper.top"),
            track("b:track/z", "copper.in1"),
        ] {
            b.owners.insert(o.reference.clone(), o);
        }
        let all = vec!["copper.top".to_owned(), "copper.in1".to_owned()];
        let at = [1_000_000, 1_000_000];
        assert_eq!(pick(&b, &all, at, 10_000).as_deref(), Some("b:track/a"));
        assert_eq!(
            pick_on(&b, &all, Some("copper.in1"), at, 10_000).as_deref(),
            Some("b:track/z"),
            "the current layer's, at the same rank and distance"
        );
        assert_eq!(
            pick_on(&b, &all, Some("copper.top"), at, 10_000).as_deref(),
            Some("b:track/a")
        );
    }

    /// [`pad_in_pour_fixture`] with R1, its courtyard drawn as four thin
    /// lines round (1, 1) to (4, 4) mm, and a track beside its middle.
    fn part_fixture() -> Board {
        let mut b = pad_in_pour_fixture();
        let bar =
            |x0: i64, y0: i64, x1: i64, y1: i64| vec![vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]];
        let (lo, hi, w) = (1_000_000, 4_000_000, 10_000);
        let part = Owner {
            reference: "b:R1".into(),
            kind: "part".into(),
            net: None,
            bbox: [lo, lo, hi, hi],
            hash: "h3".into(),
            layers: Arc::new(
                [(
                    "courtyard.top".to_string(),
                    vec![
                        bar(lo, lo, hi, lo + w),
                        bar(lo, hi - w, hi, hi),
                        bar(lo, lo, lo + w, hi),
                        bar(hi - w, lo, hi, hi),
                    ],
                )]
                .into(),
            ),
        };
        let track = Owner {
            reference: "b:track/t".into(),
            kind: "track".into(),
            net: None,
            bbox: [3_500_000, 0, 3_600_000, 10_000_000],
            hash: "h4".into(),
            layers: Arc::new(
                [(
                    "copper.top".to_string(),
                    vec![bar(3_500_000, 0, 3_600_000, 10_000_000)],
                )]
                .into(),
            ),
        };
        let mut courtyard = b.layers[1].clone();
        courtyard.name = "courtyard.top".into();
        b.layers.push(courtyard);
        for o in [part, track] {
            b.owners.insert(o.reference.clone(), o);
        }
        b
    }

    /// #2016: what is under the pointer comes before what is near it, and
    /// a part is under it anywhere in its body.
    #[test]
    fn a_click_takes_what_is_under_it_first() {
        let b = part_fixture();
        let all = b.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        let reach = 100_000;
        // In the body, on none of its lines, the track within reach.
        let beside = [3_440_000, 2_000_000];
        assert_eq!(pick(&b, &all, beside, reach).as_deref(), Some("b:R1"));
        assert_eq!(
            stack_at(&b, &all, None, beside, reach, &|_| true),
            ["b:R1", "b:track/t", "b:pour/p"]
        );
        // On the track, and on the pad.
        assert_eq!(
            stack_at(&b, &all, None, [3_550_000, 2_000_000], reach, &|_| true),
            ["b:track/t", "b:R1", "b:pour/p"]
        );
        let pad = [2_000_000, 2_000_000];
        assert_eq!(
            stack_at(&b, &all, None, pad, reach, &|_| true),
            ["b:R1/1", "b:R1", "b:pour/p"]
        );
        assert_eq!(
            stack_at(&b, &all, None, pad, reach, &|k| k != "part"),
            ["b:R1/1", "b:pour/p"],
            "the selection filter's kinds only"
        );
        // Outside the body the track within reach still wins over the pour.
        assert_eq!(
            pick(&b, &all, [3_440_000, 8_000_000], reach).as_deref(),
            Some("b:track/t")
        );
        // With none of its layers shown, a part has no body.
        assert_eq!(
            stack_at(&b, &["copper.top".into()], None, pad, reach, &|_| true),
            ["b:R1/1", "b:pour/p"]
        );
    }

    #[test]
    fn a_hull_holds_its_points_and_no_more() {
        let l = vec![
            [0, 0],
            [4, 0],
            [4, 1],
            [1, 1],
            [1, 4],
            [0, 4],
            [2, 0],
            [0, 0],
        ];
        assert_eq!(hull(l), [[0, 0], [4, 0], [4, 1], [1, 4], [0, 4]]);
        assert_eq!(hull(vec![[1, 1], [1, 1]]), [[1, 1]]);
    }

    #[test]
    fn the_filter_passes_over_kinds_it_leaves_out() {
        let b = pad_in_pour_fixture();
        let all = b.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        let at = [2_000_000, 2_000_000];
        assert_eq!(
            pick_kept(&b, &all, None, at, 10_000, &|_| true).as_deref(),
            Some("b:R1/1")
        );
        assert_eq!(
            pick_kept(&b, &all, None, at, 10_000, &|k| k != "pad").as_deref(),
            Some("b:pour/p"),
            "pads left out: the pour around it"
        );
        assert_eq!(
            pick_kept(&b, &all, None, at, 10_000, &|k| k != "pad" && k != "pour"),
            None
        );
    }

    #[test]
    fn a_box_holds_what_is_inside_it_or_touches_it() {
        let square = |x: i64| vec![[x, 0], [x + 1000, 0], [x + 1000, 1000], [x, 1000]];
        let owner = |r: &str, kind: &str, x: i64| Owner {
            reference: r.into(),
            kind: kind.into(),
            net: Some("n".into()),
            bbox: [x, 0, x + 1000, 1000],
            hash: r.into(),
            layers: Arc::new([("copper.top".to_string(), vec![vec![square(x)]])].into()),
        };
        let mut b = Board {
            id: "b".into(),
            ..Default::default()
        };
        for o in [
            owner("b:track/a", "track", 0),
            owner("b:via/v", "via", 2000),
        ] {
            b.owners.insert(o.reference.clone(), o);
        }
        let vis = vec!["copper.top".to_owned()];
        let all = |_: &str| true;
        // Wholly inside: only a.
        assert_eq!(
            in_box(&b, &vis, &all, [-10, -10, 2500, 1010], false),
            ["b:track/a"]
        );
        // Touching: both.
        assert_eq!(
            in_box(&b, &vis, &all, [-10, -10, 2500, 1010], true),
            ["b:track/a", "b:via/v"]
        );
        // A box across v's middle with no corner of v inside it.
        assert_eq!(
            in_box(&b, &vis, &all, [2500, -10, 2600, 1010], true),
            ["b:via/v"]
        );
        // A box wholly inside v: touching takes v, inside doesn't.
        assert_eq!(
            in_box(&b, &vis, &all, [2400, 400, 2600, 600], true),
            ["b:via/v"]
        );
        assert!(in_box(&b, &vis, &all, [2400, 400, 2600, 600], false).is_empty());
        // Through the filter.
        assert_eq!(
            in_box(&b, &vis, &|k| k != "via", [-10, -10, 3010, 1010], true),
            ["b:track/a"]
        );
        // Off the visible layers: nothing.
        assert!(in_box(&b, &[], &all, [-10, -10, 3010, 1010], true).is_empty());
    }

    #[test]
    fn a_pad_is_picked_over_the_pour_around_it_and_a_hole_misses_the_pour() {
        let b = pad_in_pour_fixture();
        let all = b.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        assert_eq!(
            pick(&b, &all, [2_000_000, 2_000_000], 10_000).as_deref(),
            Some("b:R1/1")
        );
        assert_eq!(
            pick(&b, &all, [8_000_000, 8_000_000], 10_000).as_deref(),
            Some("b:pour/p")
        );
        assert_eq!(
            pick(&b, &all, [5_000_000, 5_000_000], 10_000),
            None,
            "inside the pour's hole"
        );
        let only_silk = vec!["silk.top".to_string()];
        assert_eq!(
            pick(&b, &only_silk, [2_000_000, 2_000_000], 10_000),
            None,
            "a hidden layer isn't picked"
        );
    }

    #[test]
    fn near_an_edge_within_reach_picks_and_alt_on_a_pad_gives_its_net() {
        let b = pad_in_pour_fixture();
        let all = b.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        // 5 µm inside the hole, off its edge: the pour within 10 µm.
        assert_eq!(
            pick(&b, &all, [4_005_000, 5_000_000], 10_000).as_deref(),
            Some("b:pour/p")
        );
        assert_eq!(pick(&b, &all, [4_005_000, 5_000_000], 1_000), None);
        // Just off the pad but in the pour: the pad, being within reach,
        // is still frontmost.
        assert_eq!(
            pick(&b, &all, [2_505_000, 2_000_000], 10_000).as_deref(),
            Some("b:R1/1")
        );
        // Off the board's corner, diagonally: 3 and 4 µm off, 5 µm away.
        assert_eq!(
            pick(&b, &all, [-3_000, -4_000], 5_000).as_deref(),
            Some("b:pour/p")
        );
        assert_eq!(pick(&b, &all, [-3_000, -4_000], 4_999), None);
        assert_eq!(alt_pick(&b, "b:R1/1".into()), "b:net:gnd");
        assert_eq!(alt_pick(&b, "b:pour/p".into()), "b:pour/p");
    }

    #[test]
    fn overlays_are_ratsnest_quads_and_finding_rings_an_error_filled() {
        let mut b = pad_in_pour_fixture();
        let link = |a, b| Link {
            net: "gnd".into(),
            a,
            b,
        };
        b.ratsnest = vec![
            link([0, 0], [10_000_000, 0]),
            link([1, 1], [1, 1]), // nothing to draw
        ];
        let finding = |severity: &str, waived| Finding {
            id: "f".into(),
            code: "x".into(),
            severity: severity.into(),
            message: String::new(),
            refs: vec![],
            at: Some([5_000_000, 5_000_000]),
            waived,
            rule: None,
        };
        *b.findings = vec![
            finding("warning", false),
            finding("error", false),
            finding("error", true),
        ];
        let f = overlays(&b);
        assert_eq!(f.owners["ratsnest"], 0..6, "one quad");
        assert_eq!(f.owners["warning"], 6..6 + 16 * 6, "a ring of 16 quads");
        let e = f.owners["error"].clone();
        assert_eq!(
            e.len(),
            16 * 9,
            "a ring and its centre; the waived one isn't drawn"
        );
        // The quad is 0.1 mm wide along y = -5 mm from the centre.
        let ys: Vec<f32> = f.vertices[0..6].iter().map(|v| v[1]).collect();
        assert!(ys.iter().all(|y| (y + 5.0).abs() <= 0.05 + 1e-6), "{ys:?}");
        // Every ring vertex is 0.25 to 0.35 mm from the finding (the board's
        // centre), or the centre itself.
        for v in &f.vertices[6..] {
            let r = (v[0] * v[0] + v[1] * v[1]).sqrt();
            assert!(r == 0.0 || (0.25 - 1e-5..=0.35 + 1e-5).contains(&r), "{r}");
        }
        assert_eq!(Cut::of(&b).overlays.len(), f.len());
    }

    #[test]
    fn a_compare_board_reads_marks_ghosts_leaders_and_counts_and_cuts_dashes() {
        let mut v = fixture("full");
        v["against"] = json!({"rev": "HEAD", "commit": "abc"});
        v["marks"] = json!({"b:R1": "moved", "b:via/v1": "added"});
        v["ghosts"] = json!([{"ref": "b:R1", "kind": "part",
            "layers": {"silk.top": [[[[0, 0], [2_000_000, 0], [2_000_000, 2_000_000], [0, 2_000_000]]]]}}]);
        v["leaders"] = json!([{"ref": "b:R1", "from": [0, 0], "to": [2_000_000, 0]}]);
        v["counts"] = json!({"added": 1, "changed": 0, "moved": 1, "removed": 0});
        v["diff"] =
            json!({"added": [0, 200, 0], "changed": [200, 150, 0], "removed": [220, 40, 40]});
        let b = Board::from_json(&v).unwrap();
        let c = b.compare.as_ref().expect("a compare");
        assert_eq!(c.rev, "HEAD");
        assert_eq!(c.commit, "abc");
        assert_eq!(c.marks["b:R1"], crate::core::scene::Diff::Moved);
        assert_eq!(c.marks["b:via/v1"], crate::core::scene::Diff::Added);
        assert_eq!(c.ghosts[0].reference, "b:R1");
        assert_eq!(c.ghosts[0].bbox, [0, 0, 2_000_000, 2_000_000]);
        assert_eq!(c.leaders, [("b:R1".to_string(), [0, 0], [2_000_000, 0])]);
        assert_eq!(c.counts.moved, 1);
        assert_eq!(c.removed, [220, 40, 40]);
        let cut = Cut::of(&b);
        // An 8 mm ring at 0.65 mm a period: a dozen dashes, two triangles each.
        assert!(
            cut.compare.owners["ghost"].len() >= 12 * 6,
            "{:?}",
            cut.compare.owners
        );
        // A 2 mm leader: three dashes and a piece.
        assert_eq!(cut.compare.owners["leader"].len(), 4 * 6);
        // A later answer since its token keeps the compare it carries.
        let mut next = json!({"id": "b", "name": "b", "revision": "r2", "token": "t2",
            "since": "t1", "removed": [], "owners": []});
        next["against"] = v["against"].clone();
        next["marks"] = json!({});
        let held = Board {
            token: Some("t1".into()),
            ..b.clone()
        };
        let later = held.merged(&next).unwrap();
        assert!(later.compare.as_ref().unwrap().marks.is_empty());
        // Without a compare: none.
        let plain = Board::from_json(&fixture("full")).unwrap();
        assert!(plain.compare.is_none() && Cut::of(&plain).compare.is_empty());
    }
}
