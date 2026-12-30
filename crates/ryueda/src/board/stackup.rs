//! A board's stackup (design 924): its copper layers and the dielectrics
//! between them, top to bottom. Copper layers are named by position:
//! `top`, `in1` … `inN`, `bottom`. A board without one has its preset's.

use super::preset::Preset;
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use serde::{Deserialize, Serialize};

/// The most copper layers a stackup holds.
pub const MAX_COPPER: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StackLayer {
    Copper {
        thickness_nm: i64,
        /// What the layer carries (ryueda 19.D, board format 6): signal
        /// by default.
        #[serde(default, skip_serializing_if = "Role::is_signal")]
        role: Role,
        /// A plane's nets, by board net name (`rail:gnd`), for a `plane`
        /// or `mixed` layer.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        nets: Vec<String>,
    },
    Dielectric {
        thickness_nm: i64,
        /// A core or a prepreg (ryueda 19.D, board format 6).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        form: Option<Form>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        material: Option<String>,
        /// Relative permittivity and loss tangent in millionths: stage
        /// 8's impedance reads εr, ryueda 12.D's channels both.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        er_ppm: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        loss_ppm: Option<i64>,
        /// The frequency εr and the loss tangent were measured at, Hz
        /// (ryueda 12.D, board format 4): a channel then takes the
        /// Djordjevic-Sarkar wideband model; without it both hold
        /// constant over frequency.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        er_at_hz: Option<i64>,
    },
}

/// What a copper layer carries (ryueda 19.D).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    Signal,
    Plane,
    Mixed,
}

impl Role {
    pub fn is_signal(&self) -> bool {
        *self == Role::Signal
    }

    pub fn word(self) -> &'static str {
        match self {
            Role::Signal => "signal",
            Role::Plane => "plane",
            Role::Mixed => "mixed",
        }
    }
}

/// A dielectric's form (ryueda 19.D).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Form {
    Core,
    Prepreg,
}

/// What kind of via a span makes (ryueda 19.D).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpanKind {
    Through,
    Blind,
    Buried,
    Micro,
}

/// A via span the board may make (ryueda 19.D): from one copper layer
/// down to another, with the drill and diameter the fab makes it at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub id: String,
    pub from: super::file::CopperLayer,
    pub to: super::file::CopperLayer,
    pub kind: SpanKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drill_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_nm: Option<i64>,
}

/// A surface finish (ryueda 19.D).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Finish {
    Hasl,
    LfHasl,
    Enig,
    Osp,
    ImmersionSilver,
    ImmersionTin,
    Enepig,
    HardGold,
}

/// A solder mask's or silkscreen's colour (ryueda 19.D).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Colour {
    Green,
    Red,
    Yellow,
    Blue,
    White,
    Black,
    Purple,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stackup {
    pub layers: Vec<StackLayer>,
    /// The copper's RMS surface roughness, nanometres (ryueda 12.D,
    /// board format 4): a channel's conductor loss takes Hammerstad's
    /// roughness factor from it; smooth without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_nm: Option<i64>,
    /// The via spans the board may make (ryueda 19.D, board format 6):
    /// when present, every via's span is one of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spans: Option<Vec<Span>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<Finish>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_colour: Option<Colour>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silk_colour: Option<Colour>,
    /// The finished board's thickness tolerance, millionths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_tolerance_ppm: Option<i64>,
    /// What the board draws on each copper layer, top to bottom ([`on`]):
    /// never written, and empty for a stackup read apart from a board.
    #[serde(skip)]
    pub drawn: Vec<Drawn>,
}

/// What a board draws on a copper layer, as a line's reference asks (#2393).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Drawn {
    /// Neither tracks nor a pour over half of the board: not yet decided.
    #[default]
    Bare,
    /// Tracks, and no pour over half of the board.
    Tracks,
    /// Pours over at least half of the board: a plane, whatever its role.
    Poured,
}

impl StackLayer {
    /// A signal copper layer `thickness_nm` thick.
    pub fn copper(thickness_nm: i64) -> StackLayer {
        StackLayer::Copper {
            thickness_nm,
            role: Role::Signal,
            nets: Vec::new(),
        }
    }

    /// A dielectric `thickness_nm` thick of `material` (εr in millionths),
    /// its form, loss and frequency unknown.
    pub fn dielectric(
        thickness_nm: i64,
        material: Option<&str>,
        er_ppm: Option<i64>,
    ) -> StackLayer {
        StackLayer::Dielectric {
            thickness_nm,
            form: None,
            material: material.map(str::to_owned),
            er_ppm,
            loss_ppm: None,
            er_at_hz: None,
        }
    }

    pub fn thickness_nm(&self) -> i64 {
        match self {
            StackLayer::Copper { thickness_nm, .. }
            | StackLayer::Dielectric { thickness_nm, .. } => *thickness_nm,
        }
    }
}

impl Stackup {
    /// Whether it holds what board format 6 adds (ryueda 19.D): a
    /// copper layer's role or nets, a dielectric's form, spans, a finish,
    /// colours or a thickness tolerance.
    pub fn has_build_data(&self) -> bool {
        self.spans.is_some()
            || self.finish.is_some()
            || self.mask_colour.is_some()
            || self.silk_colour.is_some()
            || self.thickness_tolerance_ppm.is_some()
            || self.layers.iter().any(|l| match l {
                StackLayer::Copper { role, nets, .. } => !role.is_signal() || !nets.is_empty(),
                StackLayer::Dielectric { form, .. } => form.is_some(),
            })
    }

    /// Whether it holds what board format 4 adds: a roughness or a
    /// dielectric's measurement frequency.
    pub fn has_loss_data(&self) -> bool {
        self.roughness_nm.is_some()
            || self.layers.iter().any(|l| {
                matches!(
                    l,
                    StackLayer::Dielectric {
                        er_at_hz: Some(_),
                        ..
                    }
                )
            })
    }
}

impl Stackup {
    /// How many copper layers it has.
    pub fn copper(&self) -> usize {
        self.layers
            .iter()
            .filter(|l| matches!(l, StackLayer::Copper { .. }))
            .count()
    }

    /// The sum of its layers' thicknesses.
    pub fn thickness(&self) -> i64 {
        self.layers
            .iter()
            .map(|l| match l {
                StackLayer::Copper { thickness_nm, .. }
                | StackLayer::Dielectric { thickness_nm, .. } => *thickness_nm,
            })
            .sum()
    }
}

/// Whether a board file's `stackup`, as JSON, holds what board format 6
/// adds (`Stackup::has_build_data`): what `conn::format_of` asks.
pub fn has_build_data(v: &serde_json::Value) -> bool {
    [
        "spans",
        "finish",
        "mask_colour",
        "silk_colour",
        "thickness_tolerance_ppm",
    ]
    .iter()
    .any(|k| v.get(*k).is_some())
        || v["layers"].as_array().is_some_and(|l| {
            l.iter()
                .any(|x| ["role", "nets", "form"].iter().any(|k| x.get(*k).is_some()))
        })
}

/// What is wrong with a stackup: at most one fault, at `/stackup`.
pub fn judge(s: &Stackup) -> Vec<Fault> {
    let copper = |l: &StackLayer| matches!(l, StackLayer::Copper { .. });
    let why = if s.layers.first().is_none_or(|l| !copper(l))
        || s.layers.last().is_none_or(|l| !copper(l))
    {
        Some("starts and ends with copper")
    } else if s.layers.windows(2).any(|w| copper(&w[0]) == copper(&w[1])) {
        Some("alternates copper and dielectric")
    } else if !(2..=MAX_COPPER).contains(&s.copper()) {
        Some("has 2 to 32 copper layers")
    } else if s.layers.iter().any(|l| match l {
        StackLayer::Copper { thickness_nm, .. } | StackLayer::Dielectric { thickness_nm, .. } => {
            *thickness_nm <= 0
        }
    }) {
        Some("has positive thicknesses")
    } else if s.roughness_nm.is_some_and(|r| r < 0)
        || s.layers.iter().any(|l| {
            matches!(l, StackLayer::Dielectric { er_at_hz: Some(f), .. } if *f <= 0)
                || matches!(l, StackLayer::Dielectric { loss_ppm: Some(t), .. } if *t < 0)
        })
    {
        Some(
            "has a roughness of at least 0, loss tangents of at least 0 and measurement frequencies above 0",
        )
    } else if s.layers.iter().any(
        |l| matches!(l, StackLayer::Copper { role: Role::Signal, nets, .. } if !nets.is_empty()),
    ) {
        Some("gives nets only to plane and mixed copper layers")
    } else if s.thickness_tolerance_ppm.is_some_and(|t| t < 0) {
        Some("has a thickness tolerance of at least 0")
    } else {
        s.spans
            .as_deref()
            .and_then(|spans| span_fault(spans, s.copper()))
    };
    why.map(|w| {
        Fault::error(Code::BoardStackupInvalid, format!("a stackup {w}"))
            .with("pointer", "/stackup")
    })
    .into_iter()
    .collect()
}

/// What is wrong with a stackup's spans over `n` copper layers, as the
/// end of "a stackup …".
fn span_fault(spans: &[Span], n: usize) -> Option<&'static str> {
    let mut ids = std::collections::BTreeSet::new();
    for sp in spans {
        if sp.id.is_empty() || !ids.insert(sp.id.as_str()) {
            return Some("names each span once");
        }
        let (Some(f), Some(t)) = (sp.from.index(n), sp.to.index(n)) else {
            return Some("spans only copper layers it has");
        };
        if f >= t {
            return Some("spans from a layer down to one below it");
        }
        let outer = |i: usize| i == 0 || i + 1 == n;
        let fits = match sp.kind {
            SpanKind::Through => f == 0 && t + 1 == n,
            SpanKind::Blind => outer(f) != outer(t),
            SpanKind::Buried => !outer(f) && !outer(t),
            SpanKind::Micro => t == f + 1,
        };
        if !fits {
            return Some(
                "has through spans top to bottom, blind spans from an outer layer to an inner one, buried spans between inner layers and micro spans between neighbouring layers",
            );
        }
        if sp.drill_nm.is_some_and(|d| d <= 0) || sp.diameter_nm.is_some_and(|d| d <= 0) {
            return Some("has positive span drills and diameters");
        }
    }
    None
}

/// The shapes' names of `n` copper layers, in stack order.
pub fn names(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            if i == 0 {
                "copper.top".to_owned()
            } else if i + 1 == n {
                "copper.bottom".to_owned()
            } else {
                format!("copper.in{i}")
            }
        })
        .collect()
}

/// `n` copper layers of the preset's copper with equal FR-4 dielectrics
/// filling its board thickness (what `--layers N` writes).
pub fn even(p: &Preset, n: usize) -> Result<Stackup> {
    if !(2..=MAX_COPPER).contains(&n) {
        return Err(Error::new(Code::InvalidParam, "--layers is 2 to 32").with("param", "layers"));
    }
    let gaps = (n - 1) as i64;
    let each = (p.board_thickness_nm - n as i64 * p.copper_thickness_nm) / gaps;
    if each <= 0 {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "{n} copper layers don't fit preset {}'s board thickness",
                p.name
            ),
        )
        .with("param", "layers"));
    }
    let mut layers = Vec::with_capacity(2 * n - 1);
    for i in 0..n {
        if i > 0 {
            layers.push(StackLayer::Dielectric {
                thickness_nm: each,
                form: None,
                material: Some("FR-4".into()),
                er_ppm: None,
                loss_ppm: None,
                er_at_hz: None,
            });
        }
        layers.push(StackLayer::copper(p.copper_thickness_nm));
    }
    Ok(Stackup {
        layers,
        ..Stackup::default()
    })
}

/// `s` with its dielectrics scaled so the whole is `target_nm` thick, its
/// copper kept (ryueda 20.A): each dielectric takes its share of the room
/// by its thickness, rounded down, and the first takes what rounding
/// leaves. `None` when the copper alone reaches `target_nm`.
pub fn fitted(s: &Stackup, target_nm: i64) -> Option<Stackup> {
    let copper: i64 = s
        .layers
        .iter()
        .filter_map(|l| match l {
            StackLayer::Copper { thickness_nm, .. } => Some(*thickness_nm),
            _ => None,
        })
        .sum();
    let dielectric = s.thickness() - copper;
    let room = target_nm - copper;
    if room <= 0 || dielectric <= 0 {
        return None;
    }
    let mut out = s.clone();
    let mut given = 0i64;
    let mut first: Option<usize> = None;
    for (i, l) in out.layers.iter_mut().enumerate() {
        if let StackLayer::Dielectric { thickness_nm, .. } = l {
            let t = (i128::from(*thickness_nm) * i128::from(room) / i128::from(dielectric)) as i64;
            *thickness_nm = t;
            given += t;
            first.get_or_insert(i);
        }
    }
    if let Some(i) = first
        && let StackLayer::Dielectric { thickness_nm, .. } = &mut out.layers[i]
    {
        *thickness_nm += room - given;
    }
    Some(out)
}

/// A board's stackup: its own, else its preset's, a built-in's or the
/// project's own (#1617), else the default's (a preset that resolves
/// nowhere is `board_preset_not_found`, the board's fault).
pub fn of(presets: &super::preset::Presets, b: &super::file::Board) -> Stackup {
    b.stackup.clone().unwrap_or_else(|| {
        super::preset::resolve_in(presets, &b.preset)
            .map(|p| p.stackup())
            .unwrap_or_else(|| super::preset::DEFAULT.stackup())
    })
}

/// How many copper layers a board has (2 when its own stackup is broken:
/// its fault says so, and nothing may index past what exists).
pub fn copper_count(presets: &super::preset::Presets, b: &super::file::Board) -> usize {
    let s = of(presets, b);
    if judge(&s).is_empty() { s.copper() } else { 2 }
}

/// A stackup entry with no `er_ppm` where a line needs one (its index in
/// `layers`): `impedance_no_data`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoData {
    pub entry: usize,
}

/// A board's stackup ([`of`]) with what the board draws on each copper
/// layer, which decides the layers its lines are referenced to (#2393).
/// Everything that reads [`line`], [`loss`] or [`references`] for a board
/// takes this one.
pub fn on(
    presets: &super::preset::Presets,
    b: &super::load::BoardFiles,
    file: &super::file::Board,
) -> Stackup {
    let mut s = of(presets, file);
    s.drawn = drawn(b, file, s.copper());
    s
}

/// What the board draws on each of its `n` copper layers. A board of two
/// layers has one reference to choose, so none is looked for.
fn drawn(b: &super::load::BoardFiles, file: &super::file::Board, n: usize) -> Vec<Drawn> {
    use ryu_copper::poly::Polygons;
    if n < 3 {
        return Vec::new();
    }
    let mut out = vec![Drawn::Bare; n];
    for t in b.tracks.values().filter_map(|t| t.item.as_ref().ok()) {
        if let Some(l) = t.layer.index(n).filter(|l| *l < n) {
            out[l] = Drawn::Tracks;
        }
    }
    let mut pours: Vec<Vec<&super::pour::Pour>> = vec![Vec::new(); n];
    for p in b.pours.values().filter_map(|p| p.item.as_ref().ok()) {
        if let Some(l) = p.layer.index(n).filter(|l| *l < n) {
            pours[l].push(p);
        }
    }
    let outline = super::pour::flat(&super::shapes::outline_of_file(file).0);
    let half = |a: i128| a > 0 && a * 2 >= outline.area2();
    for (l, ps) in pours.iter().enumerate() {
        if ps.iter().any(|p| p.whole) {
            out[l] = Drawn::Poured;
            continue;
        }
        let areas: Vec<Polygons> = ps
            .iter()
            .map(|p| super::pour::boundary(p, &outline))
            .collect();
        // Their union only where neither one alone nor all together say.
        if areas.iter().any(|a| half(a.area2()))
            || (half(areas.iter().map(Polygons::area2).sum())
                && half(ryu_copper::fill::union_all(&areas).area2()))
        {
            out[l] = Drawn::Poured;
        }
    }
    out
}

/// The copper entries of a stackup, by their index in `layers`.
fn copper_at(s: &Stackup) -> Vec<usize> {
    s.layers
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l, StackLayer::Copper { .. }))
        .map(|(i, _)| i)
        .collect()
}

/// The copper layer a line on `layer` is referenced to above it and below
/// it (#2393), as positions: the nearest that isn't a signal layer, or the
/// neighbour where none past it is. A layer is passed over as a signal
/// layer when its role says so in a stackup that gives any layer a role,
/// or when the board draws tracks on it, and in either case no pours over
/// half of the board ([`Drawn`]). One with nothing on it yet and no role
/// anywhere stays the reference: a plane may be still to draw.
pub fn references(s: &Stackup, layer: usize) -> [Option<usize>; 2] {
    let roles: Vec<Role> = s
        .layers
        .iter()
        .filter_map(|l| match l {
            StackLayer::Copper { role, .. } => Some(*role),
            StackLayer::Dielectric { .. } => None,
        })
        .collect();
    let given = roles.iter().any(|r| !r.is_signal());
    let signal = |k: usize| {
        roles[k].is_signal()
            && match s.drawn.get(k).copied().unwrap_or_default() {
                Drawn::Poured => false,
                Drawn::Tracks => true,
                Drawn::Bare => given,
            }
    };
    let above = layer
        .checked_sub(1)
        .map(|near| (0..layer).rev().find(|k| !signal(*k)).unwrap_or(near));
    let below = (layer + 1 < roles.len()).then(|| {
        (layer + 1..roles.len())
            .find(|k| !signal(*k))
            .unwrap_or(layer + 1)
    });
    [above, below]
}

/// What lies between two copper entries of `layers`: how far apart they
/// are, the copper between them counted, with the mean εr of the
/// dielectrics there by thickness (an approximation, stated: resin fills
/// between a passed layer's tracks).
fn between(s: &Stackup, a: usize, b: usize) -> std::result::Result<(f64, f64), NoData> {
    let (lo, hi) = (a.min(b), a.max(b));
    let one = |i: usize| match &s.layers[i] {
        StackLayer::Dielectric {
            thickness_nm,
            er_ppm: Some(er),
            ..
        } => Ok((*thickness_nm as f64, *er as f64 / 1_000_000.0)),
        _ => Err(NoData { entry: i }),
    };
    if hi - lo == 2 {
        return one(lo + 1);
    }
    let (mut h, mut d, mut er_d) = (0.0, 0.0, 0.0);
    for i in lo + 1..hi {
        if let StackLayer::Copper { thickness_nm, .. } = &s.layers[i] {
            h += *thickness_nm as f64;
        } else {
            let (t, er) = one(i)?;
            h += t;
            d += t;
            er_d += t * er;
        }
    }
    Ok((h, er_d / d))
}

/// The line a track on copper layer `layer` makes (design 1036, ryueda
/// 8.C): an outer layer is microstrip over its reference ([`references`]);
/// an inner layer is stripline between its two, its εr the
/// thickness-weighted mean of what is on each side (an approximation,
/// stated). Outer layers are coated microstrip under `mask` when the
/// preset has one (#1246). Thicknesses in nanometres.
/// The stackup must be valid ([`judge`]) and hold `layer`.
pub fn line(
    s: &Stackup,
    layer: usize,
    mask: Option<super::preset::SolderMask>,
) -> std::result::Result<ryu_board::impedance::Geometry, NoData> {
    use ryu_board::impedance::Geometry;
    let copper = copper_at(s);
    let t = copper_nm(s, copper[layer]);
    match references(s, layer) {
        [Some(a), Some(b)] => {
            let (h1, e1) = between(s, copper[layer], copper[a])?;
            let (h2, e2) = between(s, copper[layer], copper[b])?;
            Ok(Geometry::Stripline {
                h1,
                h2,
                t,
                er: (h1 * e1 + h2 * e2) / (h1 + h2),
            })
        }
        [Some(r), None] | [None, Some(r)] => {
            let (h, er) = between(s, copper[layer], copper[r])?;
            Ok(microstrip(h, t, er, mask))
        }
        [None, None] => Err(NoData {
            entry: copper[layer],
        }),
    }
}

/// An outer layer's line where its reference has a void: against the next
/// plane past the reference, or the next copper where none is; `None` on
/// an inner layer, with no copper past it or no εr on the way.
pub fn far_line(
    s: &Stackup,
    layer: usize,
    mask: Option<super::preset::SolderMask>,
) -> Option<ryu_board::impedance::Geometry> {
    let copper = copper_at(s);
    let past = match references(s, layer) {
        [None, Some(r)] => references(s, r)[1],
        [Some(r), None] => references(s, r)[0],
        _ => None,
    }?;
    let (h, er) = between(s, copper[layer], copper[past]).ok()?;
    Some(microstrip(h, copper_nm(s, copper[layer]), er, mask))
}

fn copper_nm(s: &Stackup, entry: usize) -> f64 {
    match s.layers[entry] {
        StackLayer::Copper { thickness_nm, .. } | StackLayer::Dielectric { thickness_nm, .. } => {
            thickness_nm as f64
        }
    }
}

fn microstrip(
    h: f64,
    t: f64,
    er: f64,
    mask: Option<super::preset::SolderMask>,
) -> ryu_board::impedance::Geometry {
    use ryu_board::impedance::{Geometry, Mask};
    match mask {
        Some(m) => Geometry::CoatedMicrostrip {
            h,
            t,
            er,
            mask: Mask {
                c: m.thickness_nm as f64,
                er: m.er_ppm as f64 / 1_000_000.0,
            },
        },
        None => Geometry::Microstrip { h, t, er },
    }
}

/// What a track on copper layer `layer` loses (ryueda 12.D): copper's
/// conductivity and the stackup's roughness; the loss tangent of the
/// dielectric between the layer and what it is referenced to, their
/// thickness-weighted mean (as [`line`] takes εr); and the frequency the
/// first of them was measured at, when it says. A dielectric with no
/// `loss_ppm` is lossless. The stackup must be valid and hold `layer`.
pub fn loss(s: &Stackup, layer: usize) -> ryu_board::impedance::Loss {
    let copper = copper_at(s);
    let at = copper[layer];
    let near = references(s, layer)
        .into_iter()
        .flatten()
        .flat_map(|r| at.min(copper[r]) + 1..at.max(copper[r]));
    let (mut t_sum, mut h_sum, mut at_hz) = (0.0, 0.0, None);
    for i in near {
        if let StackLayer::Dielectric {
            thickness_nm,
            loss_ppm,
            er_at_hz,
            ..
        } = &s.layers[i]
        {
            let h = *thickness_nm as f64;
            t_sum += h * loss_ppm.unwrap_or(0) as f64 / 1_000_000.0;
            h_sum += h;
            at_hz = at_hz.or(er_at_hz.map(|f| f as f64));
        }
    }
    ryu_board::impedance::Loss {
        sigma: ryu_board::impedance::COPPER_SIGMA,
        rough_rms: s.roughness_nm.unwrap_or(0) as f64 / 1e9,
        tan_d: if h_sum > 0.0 { t_sum / h_sum } else { 0.0 },
        at_hz,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn roles_spans_and_finish_read_back_and_are_judged() {
        let text = r#"{"layers":[
            {"kind":"copper","thickness_nm":35000},
            {"kind":"dielectric","thickness_nm":210400,"form":"prepreg","material":"7628","er_ppm":4400000},
            {"kind":"copper","thickness_nm":15200,"role":"plane","nets":["rail:gnd"]},
            {"kind":"dielectric","thickness_nm":1065000,"form":"core"},
            {"kind":"copper","thickness_nm":15200,"role":"mixed","nets":["rail:vin","rail:v3v3"]},
            {"kind":"dielectric","thickness_nm":210400,"form":"prepreg"},
            {"kind":"copper","thickness_nm":35000}],
            "spans":[{"id":"th","from":"top","to":"bottom","kind":"through"},
                     {"id":"b1","from":"top","to":"in1","kind":"micro","drill_nm":100000}],
            "finish":"enig","mask_colour":"green","silk_colour":"white",
            "thickness_tolerance_ppm":100000}"#;
        let s: Stackup = serde_json::from_str(text).unwrap();
        assert!(judge(&s).is_empty(), "{:?}", judge(&s));
        assert!(s.has_build_data());
        assert!(!jlc4().has_build_data());
        let back: Stackup = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        let bad = |edit: &dyn Fn(&mut Stackup), why: &str| {
            let mut t = s.clone();
            edit(&mut t);
            let f = judge(&t);
            assert_eq!(f.len(), 1, "{why}");
            assert!(
                f[0].error.message.contains(why),
                "{} has {why}",
                f[0].error.message
            );
        };
        bad(
            &|t| {
                t.layers[0] = StackLayer::Copper {
                    thickness_nm: 35_000,
                    role: Role::Signal,
                    nets: vec!["gnd".into()],
                }
            },
            "gives nets only to plane and mixed",
        );
        bad(
            &|t| t.thickness_tolerance_ppm = Some(-1),
            "thickness tolerance",
        );
        bad(
            &|t| t.spans.as_mut().unwrap()[1].id = "th".into(),
            "names each span once",
        );
        bad(
            &|t| t.spans.as_mut().unwrap()[1].to = super::super::file::CopperLayer::Inner(5),
            "only copper layers it has",
        );
        bad(
            &|t| t.spans.as_mut().unwrap()[1].kind = SpanKind::Buried,
            "buried spans between inner layers",
        );
        bad(
            &|t| t.spans.as_mut().unwrap()[0].to = super::super::file::CopperLayer::Inner(2),
            "through spans top to bottom",
        );
        bad(
            &|t| t.spans.as_mut().unwrap()[1].drill_nm = Some(0),
            "positive span drills",
        );
    }

    /// Copper 0.6 mil thick, a letter a layer (`s` signal, `p` plane,
    /// `m` mixed), with these dielectrics between, in mils, of εr 3.97.
    fn stack(roles: &str, mils: &[i64]) -> Stackup {
        let mut layers = Vec::new();
        for (i, r) in roles.chars().enumerate() {
            if i > 0 {
                layers.push(StackLayer::dielectric(
                    mils[i - 1] * 25_400,
                    None,
                    Some(3_970_000),
                ));
            }
            layers.push(StackLayer::Copper {
                thickness_nm: 15_240,
                role: match r {
                    'p' => Role::Plane,
                    'm' => Role::Mixed,
                    _ => Role::Signal,
                },
                nets: Vec::new(),
            });
        }
        let s = Stackup {
            layers,
            ..Stackup::default()
        };
        assert!(judge(&s).is_empty(), "{:?}", judge(&s));
        s
    }

    /// #2393: a line is referenced to the planes, past any signal layer
    /// between, on outer layers and inner ones.
    #[test]
    fn a_line_is_referenced_to_the_planes_not_the_layers_beside_it() {
        // Every signal layer beside planes: the neighbours, as before.
        let s = stack("spps", &[3, 5, 3]);
        assert_eq!(references(&s, 0), [None, Some(1)]);
        assert_eq!(references(&s, 3), [Some(2), None]);
        // Dual stripline.
        let s = stack("pssp", &[3, 5, 3]);
        assert_eq!(references(&s, 1), [Some(0), Some(3)]);
        assert_eq!(references(&s, 2), [Some(0), Some(3)]);
        // An outer layer over a signal layer, either way up.
        let s = stack("ssps", &[5, 3, 5]);
        assert_eq!(references(&s, 0), [None, Some(2)]);
        assert_eq!(references(&s, 3), [Some(2), None]);
        assert_eq!(references(&stack("spss", &[5, 3, 5]), 3), [Some(1), None]);
        // No plane on one side: the neighbour there.
        assert_eq!(references(&s, 1), [Some(0), Some(2)]);
        // A mixed layer is a plane too.
        let s = stack("smssps", &[3; 5]);
        assert_eq!(references(&s, 3), [Some(1), Some(4)]);
        // Two layers: one reference to choose.
        assert_eq!(references(&stack("ss", &[60]), 0), [None, Some(1)]);
    }

    /// Where no layer has a role, the board's own copper says: tracks and
    /// no pour make a signal layer, a pour a plane, and a layer with
    /// nothing on it yet is still taken for one.
    #[test]
    fn a_stackup_with_no_roles_asks_what_the_board_draws() {
        let mut s = stack("ssssss", &[3; 5]);
        assert_eq!(references(&s, 2), [Some(1), Some(3)], "nothing known");
        s.drawn = vec![Drawn::Bare; 6];
        assert_eq!(references(&s, 2), [Some(1), Some(3)], "nothing drawn");
        s.drawn[1] = Drawn::Poured;
        s.drawn[2] = Drawn::Tracks;
        s.drawn[3] = Drawn::Tracks;
        assert_eq!(references(&s, 2), [Some(1), Some(4)], "in4 is yet to pour");
        assert_eq!(references(&s, 3), [Some(1), Some(4)]);
        s.drawn[3] = Drawn::Poured;
        assert_eq!(references(&s, 2), [Some(1), Some(3)]);
        // A pour over a layer of the signal role is still a plane.
        let mut s = stack("pssp", &[3, 5, 3]);
        s.drawn = vec![Drawn::Bare, Drawn::Tracks, Drawn::Poured, Drawn::Bare];
        assert_eq!(references(&s, 1), [Some(0), Some(2)]);
    }

    /// A line's impedance by a field solution, the closed forms' reference
    /// (#2393): Laplace's equation over the cross-section by finite
    /// differences on a square grid of `n` cells a mil (successive
    /// over-relaxation), the energy in the field giving the capacitance.
    /// The strip, `w` by 0.6 mil, lies `h` over a ground at the bottom in
    /// εr 3.97, which reaches the lid `up` over the strip (a plane), or
    /// stops at the strip's foot with air above it. All in mils.
    fn field(w: f64, h: f64, up: f64, air: bool, n: f64) -> f64 {
        let at = |x: f64| (x * n).round() as usize;
        let (y0, y1, rows) = (at(h), at(h + 0.6), at(h + 0.6 + up));
        let (x0, x1) = (3 * rows, 3 * rows + at(w));
        let cols = x0 + x1;
        // The permittivity of the cells above row `y`.
        let er = |y: usize, e: f64| if air && y >= y0 { 1.0 } else { e };
        let solve = |e: f64| {
            let k = |y: usize, x: usize| y * (cols + 1) + x;
            let strip = |y: usize, x: usize| (y0..=y1).contains(&y) && (x0..=x1).contains(&x);
            let mut v = vec![0.0f64; (rows + 1) * (cols + 1)];
            for y in y0..=y1 {
                for x in x0..=x1 {
                    v[k(y, x)] = 1.0;
                }
            }
            let over = 2.0 / (1.0 + ryu_math::sin(core::f64::consts::PI / rows as f64));
            loop {
                let mut most = 0.0f64;
                for y in 1..rows {
                    let (a, b) = (er(y, e), er(y - 1, e));
                    let side = (a + b) / 2.0;
                    for x in 1..cols {
                        if strip(y, x) {
                            continue;
                        }
                        let i = k(y, x);
                        let sum = side * (v[i - 1] + v[i + 1])
                            + a * v[i + cols + 1]
                            + b * v[i - cols - 1];
                        let d = over * (sum / (2.0 * (a + b)) - v[i]);
                        v[i] += d;
                        most = most.max(d.abs());
                    }
                }
                if most < 1e-7 {
                    break;
                }
            }
            let mut c = 0.0;
            for y in 0..rows {
                for x in 0..cols {
                    let (dy, dx) = (v[k(y + 1, x)] - v[k(y, x)], v[k(y, x + 1)] - v[k(y, x)]);
                    let below = if y == 0 { 0.0 } else { er(y - 1, e) };
                    c += er(y, e) * dy * dy + (er(y, e) + below) / 2.0 * dx * dx;
                }
            }
            c
        };
        const ETA0: f64 = 376.730_313_668;
        ETA0 / ryu_math::sqrt(solve(3.97) * solve(1.0))
    }

    /// The field solver on its own: a strip midway between planes, against
    /// Cohn's exact answer with Wheeler's thickness (`stripline`), and the
    /// figures the test below holds the lines to, which it gave on finer
    /// grids (20 cells a mil for the striplines, 10 for the microstrip, in
    /// a box of 10 heights).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "slow in debug builds")]
    fn the_field_solution_gives_the_figures_the_lines_are_held_to() {
        let close = |got: f64, want: f64, by: f64| {
            assert!((got / want - 1.0).abs() < by, "{got} against {want}");
        };
        let cohn = ryu_board::impedance::stripline(4.0, 8.6, 0.6, 3.97).z0;
        close(field(4.0, 4.0, 4.0, false, 10.0), cohn, 0.01);
        close(field(4.0, 3.0, 5.0, false, 10.0), 43.5, 0.01);
        close(field(4.0, 3.0, 8.6, false, 10.0), FIELD_DUAL, 0.01);
        close(field(200.0 / 25.4, 8.6, 51.6, true, 5.0), FIELD_OUTER, 0.01);
    }

    /// Ohms from [`field`]: 4 mil between planes 3 and 8.6 mil away.
    const FIELD_DUAL: f64 = 47.2;
    /// 0.2 mm over a plane 8.6 mil away, no mask.
    const FIELD_OUTER: f64 = 74.0;

    /// The heights a line has past a signal layer, and its impedance
    /// against the field solution's. The closed forms state about 3 %;
    /// against the neighbouring layer they were 8 % off the true line, and
    /// 25 % on an outer layer. Under jlc-4l's mask the same outer line is
    /// 72.3 Ω, where v0.4.1 answers 54.4.
    #[test]
    fn a_line_past_a_signal_layer_agrees_with_a_field_solution() {
        use ryu_board::impedance::Geometry;
        const MIL: f64 = 25_400.0;
        let near = |got: f64, want: f64| (got - want).abs() < 0.01;
        let s = stack("pssp", &[3, 5, 3]);
        let Ok(g @ Geometry::Stripline { h1, h2, t, er }) = line(&s, 1, None) else {
            panic!("a stripline")
        };
        // Up to the plane beside it; down past 5 mil, the signal layer's
        // own 0.6 mil and 3 mil more.
        assert_eq!((h1, h2, t), (3.0 * MIL, 8.6 * MIL, 0.6 * MIL));
        assert!((er - 3.97).abs() < 1e-12, "{er}");
        let z = g.single(4.0 * MIL).1;
        assert!(near(z, 48.54), "{z}");
        assert!((z / FIELD_DUAL - 1.0).abs() < 0.03, "{z}");
        // The other layer of the pair is its mirror.
        let Ok(m) = line(&s, 2, None) else { panic!() };
        assert!((m.single(4.0 * MIL).1 - z).abs() < 1e-9);
        // An outer layer: 5 mil, 0.6 mil of copper and 3 mil to the plane.
        let s = stack("ssps", &[5, 3, 5]);
        let Ok(g @ Geometry::Microstrip { h, .. }) = line(&s, 0, None) else {
            panic!("a microstrip")
        };
        assert_eq!(h, 8.6 * MIL);
        let z = g.single(200_000.0).1;
        assert!(near(z, 74.63), "{z}");
        assert!((z / FIELD_OUTER - 1.0).abs() < 0.03, "{z}");
        let mask = crate::board::preset::JLC_4L.solder_mask;
        let z = line(&s, 0, mask).unwrap().single(200_000.0).1;
        assert!((z - 72.3).abs() < 0.05, "{z}");
        // Over a void it runs against the next copper past the reference.
        assert!(matches!(
            far_line(&s, 0, None),
            Some(Geometry::Microstrip { h, .. }) if h == 14.2 * MIL
        ));
        assert_eq!(far_line(&stack("ss", &[60]), 0, None), None);
        assert_eq!(far_line(&stack("ppp", &[3, 3]), 1, None), None);
        // The dielectrics on the way mix by thickness, a missing εr named.
        let mut s = stack("ssps", &[5, 3, 5]);
        if let StackLayer::Dielectric {
            er_ppm, loss_ppm, ..
        } = &mut s.layers[3]
        {
            (*er_ppm, *loss_ppm) = (Some(3_170_000), Some(16_000));
        }
        let Ok(Geometry::Microstrip { er, .. }) = line(&s, 0, None) else {
            panic!()
        };
        assert!((er - (5.0 * 3.97 + 3.0 * 3.17) / 8.0).abs() < 1e-12, "{er}");
        assert!((loss(&s, 0).tan_d - 0.006).abs() < 1e-12);
        if let StackLayer::Dielectric { er_ppm, .. } = &mut s.layers[3] {
            *er_ppm = None;
        }
        assert_eq!(line(&s, 0, None), Err(NoData { entry: 3 }));
    }

    fn jlc4() -> Stackup {
        crate::board::preset::by_name("jlc-4l").unwrap().stackup()
    }

    use super::*;
    use crate::board::preset::JLC_2L;
    use crate::error::Code;

    #[test]
    fn a_fitted_stackup_has_the_asked_thickness_and_its_copper() {
        let four = crate::board::preset::by_name("jlc-4l").unwrap().stackup();
        for target in [1_600_000, 1_586_200, 1_613_801, 800_000] {
            let f = fitted(&four, target).unwrap();
            assert_eq!(f.thickness(), target);
            assert_eq!(f.copper(), four.copper());
            for (a, b) in four.layers.iter().zip(&f.layers) {
                if let (
                    StackLayer::Copper {
                        thickness_nm: x, ..
                    },
                    StackLayer::Copper {
                        thickness_nm: y, ..
                    },
                ) = (a, b)
                {
                    assert_eq!(x, y, "copper is kept");
                }
            }
            assert!(judge(&f).is_empty());
        }
        assert!(fitted(&four, 100_000).is_none(), "copper alone is thicker");
    }

    fn cu() -> StackLayer {
        StackLayer::copper(35_000)
    }
    fn fr4(t: i64) -> StackLayer {
        StackLayer::Dielectric {
            thickness_nm: t,
            form: None,
            material: Some("FR-4".into()),
            er_ppm: None,
            loss_ppm: None,
            er_at_hz: None,
        }
    }

    /// With the preset's mask an outer layer is coated (#1246); inner
    /// layers are as before, and a preset without a mask leaves the
    /// outer layers bare.
    #[test]
    fn jlc_4ls_outer_layers_are_coated() {
        use ryu_board::impedance::{Geometry, Mask};
        let s = crate::board::preset::jlc_4l_stackup();
        let mask = crate::board::preset::JLC_4L.solder_mask;
        let coated = Geometry::CoatedMicrostrip {
            h: 210_400.0,
            t: 35_000.0,
            er: 4.4,
            mask: Mask {
                c: 25_400.0,
                er: 3.8,
            },
        };
        assert_eq!(line(&s, 0, mask), Ok(coated));
        assert_eq!(line(&s, 3, mask), Ok(coated));
        assert_eq!(line(&s, 1, mask), line(&s, 1, None));
        assert!(matches!(line(&s, 0, None), Ok(Geometry::Microstrip { .. })));
    }

    #[test]
    fn each_layer_of_jlc_4l_has_its_line() {
        use ryu_board::impedance::Geometry;
        let s = crate::board::preset::jlc_4l_stackup();
        let top = Geometry::Microstrip {
            h: 210_400.0,
            t: 35_000.0,
            er: 4.4,
        };
        assert_eq!(line(&s, 0, None), Ok(top));
        assert_eq!(line(&s, 3, None), Ok(top));
        // in1: 7628 above (0.2104 mm, 4.4), the core below (1.065 mm,
        // 4.6); εr weighted by thickness.
        let er = (210_400.0 * 4.4 + 1_065_000.0 * 4.6) / (210_400.0 + 1_065_000.0);
        assert_eq!(
            line(&s, 1, None),
            Ok(Geometry::Stripline {
                h1: 210_400.0,
                h2: 1_065_000.0,
                t: 15_200.0,
                er
            })
        );
        // jlc-2l's FR-4 has no εr: no data, naming the entry.
        assert_eq!(line(&JLC_2L.stackup(), 0, None), Err(NoData { entry: 1 }));
    }

    #[test]
    fn the_presets_stackup_is_two_layers_filling_the_board() {
        let s = JLC_2L.stackup();
        assert_eq!(s.copper(), 2);
        assert_eq!(s.thickness(), JLC_2L.board_thickness_nm);
        assert!(judge(&s).is_empty());
        assert_eq!(names(2), ["copper.top", "copper.bottom"]);
        assert_eq!(
            names(4),
            ["copper.top", "copper.in1", "copper.in2", "copper.bottom"]
        );
    }

    #[test]
    fn even_stackups_fill_the_presets_thickness() {
        let s = even(&JLC_2L, 4).unwrap();
        assert_eq!(s.copper(), 4);
        assert_eq!(s.layers.len(), 7);
        // Three equal dielectrics; the remainder of the division is left out.
        assert!(JLC_2L.board_thickness_nm - s.thickness() < 3);
        assert!(judge(&s).is_empty());
        assert!(even(&JLC_2L, 1).is_err());
        assert!(even(&JLC_2L, 33).is_err());
    }

    #[test]
    fn bad_stackups_are_faults() {
        for layers in [
            vec![cu()],
            vec![cu(), cu()],
            vec![fr4(1), cu(), fr4(1), cu()],
            vec![cu(), fr4(1), fr4(1), cu()],
            vec![cu(), fr4(0), cu()],
            vec![StackLayer::copper(-1), fr4(1), cu()],
        ] {
            let f = judge(&Stackup {
                layers,
                ..Default::default()
            });
            assert_eq!(f.len(), 1, "{f:?}");
            assert_eq!(f[0].error.code, Code::BoardStackupInvalid);
            assert_eq!(f[0].error.details["pointer"], "/stackup");
        }
    }

    #[test]
    fn loss_data_is_board_format_4_and_gives_a_layers_loss() {
        let mut s = crate::board::preset::jlc_4l_stackup();
        assert!(!s.has_loss_data());
        let l = loss(&s, 0);
        assert_eq!((l.tan_d, l.rough_rms, l.at_hz), (0.0, 0.0, None));
        s.roughness_nm = Some(500);
        for x in s.layers.iter_mut() {
            if let StackLayer::Dielectric {
                loss_ppm, er_at_hz, ..
            } = x
            {
                *loss_ppm = Some(20_000);
                *er_at_hz = Some(1_000_000_000);
            }
        }
        assert!(s.has_loss_data() && judge(&s).is_empty());
        let l = loss(&s, 1);
        assert!((l.tan_d - 0.02).abs() < 1e-15);
        assert_eq!((l.rough_rms, l.at_hz), (5e-7, Some(1e9)));
        let v = serde_json::json!({"name": "b", "stackup": serde_json::to_value(&s).unwrap()});
        assert_eq!(crate::conn::format_of(crate::board::BOARD_KIND, &v), 4);
        s.roughness_nm = Some(-1);
        assert_eq!(judge(&s)[0].error.code, Code::BoardStackupInvalid);
    }

    #[test]
    fn a_stackup_reads_and_writes_canonically() {
        let v = serde_json::json!({"layers": [
            {"kind": "copper", "thickness_nm": 35000},
            {"kind": "dielectric", "thickness_nm": 1530000, "material": "FR-4", "er_ppm": 4500000},
            {"kind": "copper", "thickness_nm": 35000}]});
        let s: Stackup = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(&s).unwrap(), v);
        let bad =
            serde_json::json!({"layers": [{"kind": "copper", "thickness_nm": 1, "name": "x"}]});
        assert!(serde_json::from_value::<Stackup>(bad).is_err());
    }
}
