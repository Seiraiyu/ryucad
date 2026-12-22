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

/// The line a track on copper layer `layer` makes (design 1036, ryueda
/// 8.C): an outer layer is microstrip over its neighbouring copper across
/// the one dielectric between them; an inner layer is stripline between
/// its two neighbours, its εr the thickness-weighted mean of the two
/// dielectrics (an approximation, stated). Outer layers are coated
/// microstrip under `mask` when the preset has one (#1246). Thicknesses in nanometres.
/// The stackup must be valid ([`judge`]) and hold `layer`.
pub fn line(
    s: &Stackup,
    layer: usize,
    mask: Option<super::preset::SolderMask>,
) -> std::result::Result<ryu_board::impedance::Geometry, NoData> {
    use ryu_board::impedance::{Geometry, Mask};
    let outer = |h: f64, t: f64, er: f64| match mask {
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
    };
    let copper: Vec<usize> = s
        .layers
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l, StackLayer::Copper { .. }))
        .map(|(i, _)| i)
        .collect();
    let at = copper[layer];
    let t = match s.layers[at] {
        StackLayer::Copper { thickness_nm, .. } => thickness_nm as f64,
        StackLayer::Dielectric { .. } => unreachable!("a copper entry"),
    };
    let di = |i: usize| -> std::result::Result<(f64, f64), NoData> {
        match &s.layers[i] {
            StackLayer::Dielectric {
                thickness_nm,
                er_ppm: Some(er),
                ..
            } => Ok((*thickness_nm as f64, *er as f64 / 1_000_000.0)),
            _ => Err(NoData { entry: i }),
        }
    };
    if layer == 0 {
        let (h, er) = di(at + 1)?;
        Ok(outer(h, t, er))
    } else if layer + 1 == copper.len() {
        let (h, er) = di(at - 1)?;
        Ok(outer(h, t, er))
    } else {
        let (h1, e1) = di(at - 1)?;
        let (h2, e2) = di(at + 1)?;
        Ok(Geometry::Stripline {
            h1,
            h2,
            t,
            er: (h1 * e1 + h2 * e2) / (h1 + h2),
        })
    }
}

/// What a track on copper layer `layer` loses (ryueda 12.D): copper's
/// conductivity and the stackup's roughness; the loss tangent of the
/// dielectric under an outer layer, or the thickness-weighted mean of the
/// two around an inner one (as [`line`] takes εr); and the frequency the
/// first of them was measured at, when it says. A dielectric with no
/// `loss_ppm` is lossless. The stackup must be valid and hold `layer`.
pub fn loss(s: &Stackup, layer: usize) -> ryu_board::impedance::Loss {
    let copper: Vec<usize> = s
        .layers
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l, StackLayer::Copper { .. }))
        .map(|(i, _)| i)
        .collect();
    let at = copper[layer];
    let near: Vec<usize> = if layer == 0 {
        vec![at + 1]
    } else if layer + 1 == copper.len() {
        vec![at - 1]
    } else {
        vec![at - 1, at + 1]
    };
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
