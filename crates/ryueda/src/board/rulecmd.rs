//! `board rules show | set | unset | explain` (design 924): a board's
//! `rules.json` written by key, and its resolved rules read back.

use super::cmd::{board_of, find};
use super::rules::{
    self, FanoutDirection, FanoutPads, FanoutRule, LayerPair, LayerRule, LengthRule, MaskRule,
    PairRule, PasteRule, PiRule, PourRule, RuleSet, RulesFile, SilkTextRule, TuneRule, ViaRule,
};
use super::{RULES_FILE, RULES_KIND};
use crate::coord;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::project::Project;
use crate::server::check_revision;
use crate::session::Session;
use crate::source::join;
use crate::write::{Writes, commit};
use serde_json::{Value, json};

/// Every key `set` and `unset` take.
pub const KEYS: [&str; 97] = [
    "clearance",
    "track_width",
    "via",
    "hole_clearance",
    "edge_clearance",
    "courtyard_clearance",
    "placement_grid",
    "pour.clearance",
    "pour.min_width",
    "pour.thermal_gap",
    "pour.thermal_spoke",
    "pair.gap",
    "pair.width",
    "pair.uncoupled_max",
    "pair.skew_max",
    "pair.via_pitch",
    "pair.neck",
    "pair.phase_max",
    "length.min",
    "length.max",
    "length.match",
    "length.delay_min",
    "length.delay_max",
    "length.delay_match",
    "length.vias_match",
    "tune.amplitude",
    "tune.spacing",
    "impedance_tolerance",
    "pi.sources",
    "pi.loads",
    "pi.drop_max",
    "pi.rise_max",
    "pi.temperature",
    "pi.decoupling_loop_max",
    "fanout.direction",
    "fanout.stub_max",
    "fanout.pads",
    "layer.<L>.track_width",
    "layer.<L>.pair.gap|width",
    "layer.<top|bottom>.fanout.direction|stub_max|pads",
    "clearance_by.<A>/<B>",
    "same_net.<A>/<B>",
    "via_in_pad",
    "mask.expansion",
    "mask.none",
    "via_mask",
    "paste.margin",
    "paste.ratio",
    "paste.none",
    "mask_sliver_min",
    "silk_to_mask",
    "silk_to_via",
    "silk_to_silk",
    "silk_to_edge",
    "silk_text.height_min",
    "silk_text.stroke_min",
    "designator_orientation",
    "connect.style",
    "connect.spokes",
    "connect.spoke",
    "connect.gap",
    "connect.angle",
    "plane_clearance",
    "plane_neck_min",
    "return_path",
    "return_stitch_max",
    "acute_angle_min",
    "copper_sliver_min",
    "layer_pairs",
    "edge_clearance_by.<track|via|pad|pour|hole|silk>",
    "smd_to_corner",
    "smd_neck",
    "smd_entry.<sides|corners|angle>",
    "smd_to_plane_max",
    "neck",
    // ryueda 16.E.
    "component_spacing",
    "orientations",
    "polarised_same",
    "sides",
    "under_parts",
    // ryueda 16.F.
    "layers_allowed",
    "via_styles",
    "vias_max",
    "corners",
    "topology",
    "stub_max",
    "exposed_max",
    "parallel",
    "via_stub_max",
    "creepage",
    "layer_clearance",
    "routing_priority",
    "match_groups.<ID>",
    // ryueda 16.G.
    "testpoint_pads",
    "testpoint",
    "testpoint_required",
    "testpoint_max",
];

/// `testpoint`'s value (ryueda 16.G): `FIELD=VALUE` by commas, lengths
/// for `size_min`, `spacing_min`, `to_part_min`, `to_edge_min` and `grid`,
/// `sides=top|bottom|both` and `under_part=allow|forbid`.
fn testpoint_rule(
    t: &str,
    key: &str,
    unit: crate::units::Unit,
) -> Result<super::rules::TestpointRule> {
    use super::file::PlacementSide;
    let bad = || {
        invalid(
            "testpoint is FIELD=VALUE by commas: size_min, spacing_min, to_part_min, to_edge_min and grid lengths, sides=top|bottom|both, under_part=allow|forbid (size_min=0.8mm,sides=bottom)",
            key,
        )
    };
    let mut r = super::rules::TestpointRule::default();
    for part in t.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').ok_or_else(bad)?;
        let v = v.trim();
        let length = || coord::nm(&json!(v), unit);
        match k.trim() {
            "size_min" => r.size_min_nm = Some(length()?),
            "spacing_min" => r.spacing_min_nm = Some(length()?),
            "to_part_min" => r.to_part_min_nm = Some(length()?),
            "to_edge_min" => r.to_edge_min_nm = Some(length()?),
            "grid" => r.grid_nm = Some(length()?),
            "sides" => {
                r.sides = Some(match v {
                    "top" => vec![PlacementSide::Top],
                    "bottom" => vec![PlacementSide::Bottom],
                    "both" => vec![PlacementSide::Top, PlacementSide::Bottom],
                    _ => return Err(bad()),
                })
            }
            "under_part" => {
                r.under_part = Some(serde_json::from_value(json!(v)).map_err(|_| bad())?)
            }
            _ => return Err(bad()),
        }
    }
    if r == super::rules::TestpointRule::default() {
        return Err(bad());
    }
    Ok(r)
}

fn invalid(msg: impl Into<String>, param: &str) -> Error {
    Error::new(Code::InvalidParam, msg.into()).with("param", param)
}

fn path(id: &Id) -> String {
    join(&super::file::board_dir(id), RULES_FILE)
}

fn file_of(b: &super::load::BoardFiles) -> Result<RulesFile> {
    match &b.rules {
        None => Ok(RulesFile::default()),
        Some(l) => l.item.clone(),
    }
}

/// The rule set `class` names (the defaults without one).
fn set_of<'a>(f: &'a mut RulesFile, class: Option<&str>) -> Result<&'a mut RuleSet> {
    match class {
        None => Ok(&mut f.defaults),
        Some(c) => Ok(f.classes.entry(Id::parse(c, "class")?).or_default()),
    }
}

fn unknown(k: &str) -> Error {
    invalid(
        format!("{k} isn't a rule; rules are {}", KEYS.join(", ")),
        "set",
    )
}

/// An impedance tolerance: a percentage (`10%`) or millionths (`100000`,
/// `100000ppm`). The float only reads what the agent typed; the value
/// stored is an integer.
fn tolerance(t: &str) -> Result<i64> {
    let t = t.trim();
    let v = match t.strip_suffix('%') {
        Some(pct) => pct
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && *x >= 0.0)
            .map(|x| (x * 10_000.0 + 0.5) as i64),
        None => t
            .strip_suffix("ppm")
            .unwrap_or(t)
            .trim()
            .parse::<i64>()
            .ok(),
    };
    v.ok_or_else(|| {
        invalid(
            "impedance_tolerance is a percentage (10%) or ppm (100000)",
            "impedance_tolerance",
        )
    })
}

/// One field of a fanout rule (ryueda 17.C): `direction` (out, in, any,
/// pattern), `stub_max` (a length) or `pads` (smd, all); `None` unsets it.
fn fanout(
    r: &mut FanoutRule,
    field: &str,
    value: Option<&str>,
    unit: crate::units::Unit,
    key: &str,
) -> Result<()> {
    let word = |t: &str, words: &[&str]| -> Result<String> {
        let t = t.trim().to_ascii_lowercase();
        if words.contains(&t.as_str()) {
            Ok(t)
        } else {
            Err(invalid(
                format!("{key} is {}, not {t}", words.join(", ")),
                "set",
            ))
        }
    };
    match field {
        "direction" => {
            r.direction = match value {
                None => None,
                Some(t) => Some(match word(t, &["out", "in", "any", "pattern"])?.as_str() {
                    "out" => FanoutDirection::Out,
                    "in" => FanoutDirection::In,
                    "any" => FanoutDirection::Any,
                    _ => FanoutDirection::Pattern,
                }),
            }
        }
        "stub_max" => r.stub_max_nm = value.map(|t| coord::nm(&json!(t), unit)).transpose()?,
        "pads" => {
            r.pads = match value {
                None => None,
                Some(t) => Some(match word(t, &["smd", "all"])?.as_str() {
                    "all" => FanoutPads::All,
                    _ => FanoutPads::Smd,
                }),
            }
        }
        _ => return Err(unknown(key)),
    }
    Ok(())
}

fn apply(s: &mut RuleSet, key: &str, value: Option<&str>, unit: crate::units::Unit) -> Result<()> {
    let len = |v: &str| coord::nm(&json!(v), unit);
    match (key, value) {
        ("clearance", v) => s.clearance_nm = v.map(len).transpose()?,
        ("track_width", v) => s.track_width_nm = v.map(len).transpose()?,
        ("hole_clearance", v) => s.hole_clearance_nm = v.map(len).transpose()?,
        ("edge_clearance", v) => s.edge_clearance_nm = v.map(len).transpose()?,
        ("courtyard_clearance", v) => s.courtyard_clearance_nm = v.map(len).transpose()?,
        ("placement_grid", v) => s.placement_grid_nm = v.map(len).transpose()?,
        ("via", None) => s.via = None,
        ("via", Some(v)) => {
            let (d, dia) = v
                .split_once(',')
                .ok_or_else(|| invalid("via=DRILL,DIAMETER", "via"))?;
            s.via = Some(ViaRule {
                drill_nm: len(d)?,
                diameter_nm: len(dia)?,
            });
        }
        (k, v) if k.starts_with("pour.") => {
            // Take the pour, edit it, put it back (or none when emptied).
            let mut p = s.pour.unwrap_or_default();
            let x = v.map(len).transpose()?;
            match &k[5..] {
                "clearance" => p.clearance_nm = x,
                "min_width" => p.min_width_nm = x,
                "thermal_gap" => p.thermal_gap_nm = x,
                "thermal_spoke" => p.thermal_spoke_nm = x,
                _ => {
                    return Err(invalid(
                        format!("{k} isn't a rule; rules are {}", KEYS.join(", ")),
                        "set",
                    ));
                }
            }
            s.pour = (p != PourRule::default()).then_some(p);
        }
        // ryueda 16.F: the pair's neck, GAP=…,length=…, and its phase in
        // whole picoseconds.
        ("pair.neck", v) => {
            let mut r = s.pair.unwrap_or_default();
            r.neck = v
                .map(|t| {
                    let bad = || invalid("pair.neck is gap=G,length=L", key);
                    let (mut g, mut l) = (None, None);
                    for part in t.split(',') {
                        match part.trim().split_once('=') {
                            Some(("gap", x)) => g = Some(len(x.trim())?),
                            Some(("length", x)) => l = Some(len(x.trim())?),
                            _ => return Err(bad()),
                        }
                    }
                    match (g, l) {
                        (Some(gap_nm), Some(length_max_nm)) => Ok(super::rules::PairNeck {
                            gap_nm,
                            length_max_nm,
                        }),
                        _ => Err(bad()),
                    }
                })
                .transpose()?;
            s.pair = (r != PairRule::default()).then_some(r);
        }
        ("pair.phase_max", v) => {
            let mut r = s.pair.unwrap_or_default();
            r.phase_max_ps = v
                .map(|t| {
                    let t = t.trim();
                    t.strip_suffix("ps")
                        .unwrap_or(t)
                        .trim()
                        .parse::<i64>()
                        .ok()
                        .filter(|x| *x >= 0)
                        .ok_or_else(|| {
                            invalid("pair.phase_max is whole picoseconds (2 or 2ps)", key)
                        })
                })
                .transpose()?;
            s.pair = (r != PairRule::default()).then_some(r);
        }
        (k, v) if k.starts_with("pair.") => {
            let mut r = s.pair.unwrap_or_default();
            let x = v.map(len).transpose()?;
            match &k[5..] {
                "gap" => r.gap_nm = x,
                "width" => r.width_nm = x,
                "uncoupled_max" => r.uncoupled_max_nm = x,
                "skew_max" => r.skew_max_nm = x,
                "via_pitch" => r.via_pitch_nm = x,
                _ => return Err(unknown(k)),
            }
            s.pair = (r != PairRule::default()).then_some(r);
        }
        (k, v) if k.starts_with("length.") => {
            let mut r = s.length.unwrap_or_default();
            // ryueda 16.F: delays in whole picoseconds (`120` or `120ps`).
            let ps = |t: &str| -> Result<i64> {
                let t = t.trim();
                t.strip_suffix("ps")
                    .unwrap_or(t)
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .filter(|x| *x >= 0)
                    .ok_or_else(|| invalid(format!("{k} is whole picoseconds (120 or 120ps)"), k))
            };
            match &k[7..] {
                "min" => r.min_nm = v.map(len).transpose()?,
                "max" => r.max_nm = v.map(len).transpose()?,
                "match" => r.match_nm = v.map(len).transpose()?,
                "delay_min" => r.delay_min_ps = v.map(ps).transpose()?,
                "delay_max" => r.delay_max_ps = v.map(ps).transpose()?,
                "delay_match" => r.delay_match_ps = v.map(ps).transpose()?,
                "vias_match" => r.vias_match = v.map(|t| boolean(t, k)).transpose()?,
                _ => return Err(unknown(k)),
            }
            s.length = (r != LengthRule::default()).then_some(r);
        }
        (k, v) if k.starts_with("tune.") => {
            let mut r = s.tune.unwrap_or_default();
            let x = v.map(len).transpose()?;
            match &k[5..] {
                "amplitude" => r.amplitude_nm = x,
                "spacing" => r.spacing_nm = x,
                _ => return Err(unknown(k)),
            }
            s.tune = (r != TuneRule::default()).then_some(r);
        }
        ("impedance_tolerance", v) => {
            s.impedance_tolerance_ppm = v.map(tolerance).transpose()?;
        }
        (k, v) if k.starts_with("pi.") => {
            let mut r = s.pi.clone().unwrap_or_default();
            // Degrees as a plain number, or with C or °C.
            let degrees = |t: &str| -> Result<i64> {
                let t = t.trim().trim_end_matches('C').trim_end_matches('°').trim();
                t.parse::<f64>()
                    .ok()
                    .filter(|x| x.is_finite())
                    .map(|x| (x * 1000.0).round() as i64)
                    .ok_or_else(|| invalid(format!("{k}: {t:?} isn't degrees (10, 10 C)"), "set"))
            };
            let pads = |t: &str| -> Result<Vec<String>> {
                let l: Vec<String> = t
                    .split(',')
                    .map(|x| x.trim().to_owned())
                    .filter(|x| !x.is_empty())
                    .collect();
                for x in &l {
                    let pad = x.split_once('=').map_or(x.as_str(), |y| y.0);
                    if pad
                        .split_once('/')
                        .is_none_or(|(a, b)| a.is_empty() || b.is_empty())
                    {
                        return Err(invalid(
                            format!(
                                "{k}: {x:?} isn't a pad (REF/PAD, or REF/PAD=CURRENT for a load)"
                            ),
                            "set",
                        ));
                    }
                    if k == "pi.sources" && x.contains('=') {
                        return Err(invalid(
                            format!("{k}: a source takes no current ({x})"),
                            "set",
                        ));
                    }
                    if let Some((_, amps)) = x.split_once('=')
                        && crate::si::channel::quantity(amps, ryu_doc::units::Dim::CURRENT)
                            .filter(|a| *a > 0.0)
                            .is_none()
                    {
                        return Err(invalid(
                            format!("{k}: {amps:?} isn't a current above zero (3 A, 250 mA)"),
                            "set",
                        ));
                    }
                }
                Ok(l)
            };
            match &k[3..] {
                "sources" => r.sources = v.map(pads).transpose()?.unwrap_or_default(),
                "loads" => r.loads = v.map(pads).transpose()?.unwrap_or_default(),
                "drop_max" => r.drop_max_ppm = v.map(tolerance).transpose()?,
                "rise_max" => r.rise_max_mc = v.map(degrees).transpose()?,
                "temperature" => r.temperature_mc = v.map(degrees).transpose()?,
                "decoupling_loop_max" => r.decoupling_loop_max_nm = v.map(len).transpose()?,
                _ => return Err(unknown(k)),
            }
            s.pi = (r != PiRule::default()).then_some(r);
        }
        (k, v) if k.starts_with("fanout.") => {
            let mut r = s.fanout.unwrap_or_default();
            fanout(&mut r, &k[7..], v, unit, k)?;
            s.fanout = (r != FanoutRule::default()).then_some(r);
        }
        (k, v) if k.starts_with("layer.") => {
            let (layer, field) = k[6..].split_once('.').ok_or_else(|| {
                invalid(
                    "layer.<L>.track_width, layer.<L>.pair.gap, layer.<L>.pair.width or layer.<L>.fanout.<field>",
                    "set",
                )
            })?;
            if !rules::layer_name_ok(layer) {
                return Err(invalid(
                    format!("{layer} isn't a layer: top, in1 … or bottom"),
                    "set",
                ));
            }
            let mut r = s.layers.get(layer).copied().unwrap_or_default();
            let x = || v.map(len).transpose();
            match field {
                f if f.starts_with("fanout.") => {
                    if layer != "top" && layer != "bottom" {
                        return Err(invalid(
                            format!("{k}: pads lie on top or bottom; fanout by layer is theirs"),
                            "set",
                        ));
                    }
                    let mut fr = r.fanout.unwrap_or_default();
                    fanout(&mut fr, &f[7..], v, unit, k)?;
                    r.fanout = (fr != FanoutRule::default()).then_some(fr);
                }
                "track_width" => r.track_width_nm = x()?,
                "pair.gap" | "pair.width" => {
                    let mut pr = r.pair.unwrap_or_default();
                    if field == "pair.gap" {
                        pr.gap_nm = x()?;
                    } else {
                        pr.width_nm = x()?;
                    }
                    r.pair = (pr != LayerPair::default()).then_some(pr);
                }
                _ => return Err(unknown(k)),
            }
            if r == LayerRule::default() {
                s.layers.remove(layer);
            } else {
                s.layers.insert(layer.to_owned(), r);
            }
        }
        (k, v) if k.starts_with("clearance_by.") || k.starts_with("same_net.") => {
            let (field, pair) = k.split_once('.').expect("prefixed");
            let (a, b) = pair.split_once('/').ok_or_else(|| {
                invalid(format!("{k}: give two kinds, {field}.smd_pad/via"), "set")
            })?;
            let key = if a <= b {
                format!("{a}/{b}")
            } else {
                format!("{b}/{a}")
            };
            let map = if field == "clearance_by" {
                &mut s.clearance_by
            } else {
                &mut s.same_net
            };
            match v {
                None => {
                    map.remove(&key);
                }
                Some(v) => {
                    map.insert(key, len(v)?);
                }
            }
        }
        ("via_in_pad", v) => {
            s.via_in_pad = v
                .map(|t| {
                    serde_json::from_value(json!(t)).map_err(|_| {
                        invalid("via_in_pad is forbidden, filled or allowed", "via_in_pad")
                    })
                })
                .transpose()?;
        }
        (k, v) if k.starts_with("mask.") => {
            let mut m = s.mask.unwrap_or_default();
            match &k[5..] {
                "expansion" => m.expansion_nm = v.map(len).transpose()?,
                "none" => m.none = v.map(|t| boolean(t, k)).transpose()?,
                _ => return Err(unknown(k)),
            }
            s.mask = (m != MaskRule::default()).then_some(m);
        }
        (k, v) if k.starts_with("paste.") => {
            let mut m = s.paste.unwrap_or_default();
            match &k[6..] {
                "margin" => m.margin_nm = v.map(len).transpose()?,
                "ratio" => m.ratio_ppm = v.map(ratio).transpose()?,
                "none" => m.none = v.map(|t| boolean(t, k)).transpose()?,
                _ => return Err(unknown(k)),
            }
            s.paste = (m != PasteRule::default()).then_some(m);
        }
        ("via_mask", v) => {
            s.via_mask = v
                .map(|t| {
                    serde_json::from_value(json!(t)).map_err(|_| {
                        invalid(
                            "via_mask is tented, untented, plugged or filled",
                            "via_mask",
                        )
                    })
                })
                .transpose()?;
        }
        ("mask_sliver_min", v) => s.mask_sliver_min_nm = v.map(len).transpose()?,
        ("silk_to_mask", v) => s.silk_to_mask_nm = v.map(len).transpose()?,
        ("silk_to_via", v) => s.silk_to_via_nm = v.map(len).transpose()?,
        ("silk_to_silk", v) => s.silk_to_silk_nm = v.map(len).transpose()?,
        ("silk_to_edge", v) => s.silk_to_edge_nm = v.map(len).transpose()?,
        (k, v) if k.starts_with("silk_text.") => {
            let mut t = s.silk_text.unwrap_or_default();
            match &k[10..] {
                "height_min" => t.height_min_nm = v.map(len).transpose()?,
                "stroke_min" => t.stroke_min_nm = v.map(len).transpose()?,
                _ => return Err(unknown(k)),
            }
            s.silk_text = (t != SilkTextRule::default()).then_some(t);
        }
        ("designator_orientation", v) => {
            s.designator_orientation = v
                .map(|t| {
                    serde_json::from_value(json!(t)).map_err(|_| {
                        invalid(
                            "designator_orientation is two, four or any",
                            "designator_orientation",
                        )
                    })
                })
                .transpose()?;
        }
        // ryueda 16.C: connections, plane clearance, necks, return paths.
        (k, v) if k.starts_with("connect.") => {
            let mut c = s.connect.unwrap_or_default();
            match &k[8..] {
                "style" => {
                    c.style = v
                        .map(|t| {
                            serde_json::from_value(json!(t))
                                .map_err(|_| invalid("connect.style is thermal, solid or none", k))
                        })
                        .transpose()?
                }
                "spokes" => {
                    c.spokes = v
                        .map(|t| {
                            t.trim()
                                .parse::<u8>()
                                .ok()
                                .filter(|n| (2..=4).contains(n))
                                .ok_or_else(|| invalid("connect.spokes is 2, 3 or 4", k))
                        })
                        .transpose()?
                }
                "spoke" => c.spoke_nm = v.map(len).transpose()?,
                "gap" => c.gap_nm = v.map(len).transpose()?,
                "angle" => {
                    c.angle = v
                        .map(|t| match t.trim().trim_end_matches("deg") {
                            "0" => Ok(0),
                            "45" => Ok(45),
                            _ => Err(invalid("connect.angle is 0 or 45", k)),
                        })
                        .transpose()?
                }
                _ => return Err(unknown(k)),
            }
            s.connect = (c != super::rules::ConnectRule::default()).then_some(c);
        }
        ("plane_clearance", v) => s.plane_clearance_nm = v.map(len).transpose()?,
        ("plane_neck_min", v) => s.plane_neck_min_nm = v.map(len).transpose()?,
        ("return_stitch_max", v) => s.return_stitch_max_nm = v.map(len).transpose()?,
        ("stub_max", v) => s.stub_max_nm = v.map(len).transpose()?,
        ("exposed_max", v) => s.exposed_max_nm = v.map(len).transpose()?,
        ("via_stub_max", v) => s.via_stub_max_nm = v.map(len).transpose()?,
        ("creepage", v) => s.creepage_nm = v.map(len).transpose()?,
        ("layer_clearance", v) => s.layer_clearance_nm = v.map(len).transpose()?,
        // ryueda 16.F: GAP,LENGTH[,adjacent] by semicolons.
        ("parallel", v) => {
            let bad = || {
                invalid(
                    "parallel is GAP,LENGTH[,adjacent] by semicolons (0.2,10;0.4,25,adjacent)",
                    key,
                )
            };
            s.parallel = v
                .map(|t| {
                    t.split(';')
                        .map(|e| {
                            let parts: Vec<&str> = e.split(',').map(str::trim).collect();
                            let (gap, length, adj) = match parts.as_slice() {
                                [g, l] => (g, l, false),
                                [g, l, "adjacent"] => (g, l, true),
                                _ => return Err(bad()),
                            };
                            Ok(super::rules::ParallelRule {
                                gap_nm: len(gap).map_err(|_| bad())?,
                                length_max_nm: len(length).map_err(|_| bad())?,
                                layer_adjacent: adj,
                            })
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?;
        }
        ("return_path", v) => {
            s.return_path = v
                .map(|t| {
                    serde_json::from_value(json!(t))
                        .map_err(|_| invalid("return_path is error, warning or off", "return_path"))
                })
                .transpose()?;
        }
        // ryueda 16.D: copper and SMT pads.
        ("acute_angle_min", v) => {
            s.acute_angle_min_mdeg = v
                .map(|t| {
                    let t = t.trim();
                    let t = t
                        .strip_suffix("deg")
                        .or_else(|| t.strip_suffix('°'))
                        .unwrap_or(t);
                    scaled(t, 3).ok_or_else(|| {
                        invalid("acute_angle_min is an angle in degrees (60, 22.5deg)", key)
                    })
                })
                .transpose()?;
        }
        ("copper_sliver_min", v) => s.copper_sliver_min_nm = v.map(len).transpose()?,
        ("smd_to_corner", v) => s.smd_to_corner_nm = v.map(len).transpose()?,
        ("smd_to_plane_max", v) => s.smd_to_plane_max_nm = v.map(len).transpose()?,
        ("smd_neck", v) => {
            s.smd_neck = v
                .map(|t| {
                    let t = t.trim();
                    match t.strip_suffix('%') {
                        Some(p) => scaled(p.trim(), 4),
                        None => t.strip_suffix("ppm").unwrap_or(t).trim().parse().ok(),
                    }
                    .map(|width_max_ppm| super::rules::SmdNeck { width_max_ppm })
                    .ok_or_else(|| {
                        invalid(
                            "smd_neck is a share of the pad: a percentage (80%) or ppm (800000)",
                            key,
                        )
                    })
                })
                .transpose()?;
        }
        ("layers_allowed", v) => {
            s.layers_allowed = v.map(|t| {
                t.split(',')
                    .map(|l| l.trim().to_owned())
                    .filter(|l| !l.is_empty())
                    .collect()
            });
        }
        // ryueda 16.F: KIND[;PAD,PAD…] (the schedule after a semicolon).
        ("topology", v) => {
            s.topology = v
                .map(|t| {
                    let (kind, sched) = match t.split_once(';') {
                        Some((k, rest)) => (k.trim(), Some(rest)),
                        None => (t.trim(), None),
                    };
                    let kind = serde_json::from_value(json!(kind)).map_err(|_| {
                        invalid(
                            "topology is shortest, daisy_chain, daisy_mid_driven, star or fly_by, then ;PAD,PAD… for its schedule (daisy_chain;U1/3,R4/1,R5/1)",
                            key,
                        )
                    })?;
                    Ok(super::topology::TopologyRule {
                        kind,
                        schedule: sched.map(|r| {
                            r.split(',')
                                .map(str::trim)
                                .filter(|x| !x.is_empty())
                                .map(str::to_owned)
                                .collect()
                        }),
                    })
                })
                .transpose()?;
        }
        // ryueda 16.F: STYLE[,setback=L][,radius=L].
        ("corners", v) => {
            s.corners = v
                .map(|t| {
                    let bad = || {
                        invalid(
                            "corners is any, 45, 90 or arc, then setback=L or radius=L (45,setback=0.2mm)",
                            key,
                        )
                    };
                    let mut parts = t.split(',').map(str::trim);
                    let style = serde_json::from_value(json!(parts.next().unwrap_or("")))
                        .map_err(|_| bad())?;
                    let mut c = super::rules::CornerRule {
                        style,
                        setback_min_nm: None,
                        radius_min_nm: None,
                    };
                    for part in parts {
                        match part.split_once('=') {
                            Some(("setback", x)) => c.setback_min_nm = Some(len(x.trim())?),
                            Some(("radius", x)) => c.radius_min_nm = Some(len(x.trim())?),
                            _ => return Err(bad()),
                        }
                    }
                    Ok(c)
                })
                .transpose()?;
        }
        ("routing_priority", v) => {
            s.routing_priority = v
                .map(|t| {
                    t.trim().parse::<u32>().map_err(|_| {
                        invalid("routing_priority is a whole number, higher first", key)
                    })
                })
                .transpose()?;
        }
        // ryueda 16.G: a query in JSON ({"all": [{"kind": "via"}, {"net": "SWD*"}]}).
        ("testpoint_pads", v) => {
            s.testpoint_pads = v
                .map(|t| {
                    serde_json::from_str(t).map_err(|e| {
                        invalid(
                            format!("testpoint_pads is a query in JSON ({{\"all\": [{{\"kind\": \"via\"}}, {{\"net\": \"SWD*\"}}]}}): {e}"),
                            key,
                        )
                    })
                })
                .transpose()?;
        }
        // ryueda 16.G: FIELD=VALUE by commas (size_min=0.8mm,sides=bottom,
        // under_part=forbid,grid=0.05mm).
        ("testpoint", v) => {
            s.testpoint = v.map(|t| testpoint_rule(t, key, unit)).transpose()?;
        }
        ("testpoint_required", v) => {
            s.testpoint_required = v
                .map(|t| {
                    serde_json::from_value(json!(t.trim()))
                        .map_err(|_| invalid("testpoint_required is none, one or each_end", key))
                })
                .transpose()?;
        }
        ("testpoint_max", v) => {
            s.testpoint_max = v
                .map(|t| {
                    t.trim()
                        .parse::<u32>()
                        .map_err(|_| invalid("testpoint_max is a whole number of test points", key))
                })
                .transpose()?;
        }
        ("vias_max", v) => {
            s.vias_max = v
                .map(|t| {
                    t.trim()
                        .parse::<u32>()
                        .map_err(|_| invalid("vias_max is a whole number of vias", key))
                })
                .transpose()?;
        }
        // ryueda 16.F: ID,DRILL,DIAMETER[,FROM-TO][,MASK] by semicolons.
        ("via_styles", v) => {
            let bad = || {
                invalid(
                    "via_styles is ID,DRILL,DIAMETER[,FROM-TO][,MASK] by semicolons (std,0.3,0.6;micro,0.1,0.25,top-in1,filled)",
                    key,
                )
            };
            s.via_styles = v
                .map(|t| {
                    t.split(';')
                        .filter(|x| !x.trim().is_empty())
                        .map(|x| {
                            let f: Vec<&str> = x.split(',').map(str::trim).collect();
                            let [id, drill, dia, rest @ ..] = f.as_slice() else {
                                return Err(bad());
                            };
                            let mut st = rules::ViaStyle {
                                id: (*id).to_owned(),
                                drill_nm: len(drill)?,
                                diameter_nm: len(dia)?,
                                from: None,
                                to: None,
                                mask: None,
                            };
                            for r in rest {
                                if let Some((a, b)) = r.split_once('-') {
                                    st.from = Some(a.trim().to_owned());
                                    st.to = Some(b.trim().to_owned());
                                } else {
                                    st.mask =
                                        Some(serde_json::from_value(json!(r)).map_err(|_| bad())?);
                                }
                            }
                            Ok(st)
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?;
        }
        ("layer_pairs", v) => {
            s.layer_pairs = v
                .map(|t| {
                    t.split(',')
                        .map(|p| match p.trim().split_once(':') {
                            Some((a, b)) if !a.trim().is_empty() && !b.trim().is_empty() => {
                                Ok([a.trim().to_owned(), b.trim().to_owned()])
                            }
                            _ => Err(invalid(
                                "layer_pairs is FROM:TO pairs by commas (top:in1,top:bottom)",
                                key,
                            )),
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?;
        }
        (k, v) if k.starts_with("edge_clearance_by.") => {
            let mut e = s.edge_clearance_by.unwrap_or_default();
            let x = v.map(len).transpose()?;
            match &k["edge_clearance_by.".len()..] {
                "track" => e.track = x,
                "via" => e.via = x,
                "pad" => e.pad = x,
                "pour" => e.pour = x,
                "hole" => e.hole = x,
                "silk" => e.silk = x,
                _ => return Err(unknown(k)),
            }
            s.edge_clearance_by = (e != super::rules::EdgeBy::default()).then_some(e);
        }
        (k, v) if k.starts_with("smd_entry.") => {
            use super::rules::SmdEntry;
            let mut e = s.smd_entry.unwrap_or(SmdEntry::DEFAULT);
            fn read<T: serde::de::DeserializeOwned>(
                v: Option<&str>,
                k: &str,
                what: &str,
            ) -> Result<Option<T>> {
                v.map(|t| serde_json::from_value(json!(t.trim())))
                    .transpose()
                    .map_err(|_| invalid(format!("{k} is {what}"), k))
            }
            match &k["smd_entry.".len()..] {
                "sides" => {
                    e.sides = read(v, k, "any, ends or sides")?.unwrap_or(SmdEntry::DEFAULT.sides)
                }
                "corners" => {
                    e.corners = read(v, k, "allow or forbid")?.unwrap_or(SmdEntry::DEFAULT.corners)
                }
                "angle" => e.angle = read(v, k, "any or axis")?.unwrap_or(SmdEntry::DEFAULT.angle),
                _ => return Err(unknown(k)),
            }
            // Unsetting the last field that differs drops the rule; a set
            // keeps it, even at the default, so a scoped rule can say so
            // over a class.
            s.smd_entry = (v.is_some() || e != SmdEntry::DEFAULT).then_some(e);
        }
        ("neck", v) => {
            s.neck = v
                .map(|t| {
                    let bad = || invalid("neck is width=W,length=L", key);
                    let (mut w, mut l) = (None, None);
                    for part in t.split(',') {
                        match part.trim().split_once('=') {
                            Some(("width", x)) => w = Some(len(x.trim())?),
                            Some(("length", x)) => l = Some(len(x.trim())?),
                            _ => return Err(bad()),
                        }
                    }
                    match (w, l) {
                        (Some(width_min_nm), Some(length_max_nm)) => Ok(super::rules::NeckRule {
                            width_min_nm,
                            length_max_nm,
                        }),
                        _ => Err(bad()),
                    }
                })
                .transpose()?;
        }
        // ryueda 16.E: placement.
        ("component_spacing", v) => {
            s.component_spacing = v
                .map(|t| {
                    let bad = || {
                        invalid(
                            "component_spacing is a length, or side=L,end=L,side_end=L[,vertical=L]",
                            key,
                        )
                    };
                    if !t.contains('=') {
                        let d = len(t.trim())?;
                        return Ok(super::rules::ComponentSpacing {
                            side_nm: d,
                            end_nm: d,
                            side_end_nm: d,
                            vertical_nm: None,
                        });
                    }
                    let (mut side, mut end, mut side_end, mut vertical) = (None, None, None, None);
                    for part in t.split(',') {
                        match part.trim().split_once('=') {
                            Some(("side", x)) => side = Some(len(x.trim())?),
                            Some(("end", x)) => end = Some(len(x.trim())?),
                            Some(("side_end", x)) => side_end = Some(len(x.trim())?),
                            Some(("vertical", x)) => vertical = Some(len(x.trim())?),
                            _ => return Err(bad()),
                        }
                    }
                    match (side, end, side_end) {
                        (Some(side_nm), Some(end_nm), Some(side_end_nm)) => {
                            Ok(super::rules::ComponentSpacing {
                                side_nm,
                                end_nm,
                                side_end_nm,
                                vertical_nm: vertical,
                            })
                        }
                        _ => Err(bad()),
                    }
                })
                .transpose()?;
        }
        ("orientations", v) => {
            s.orientations = v
                .map(|t| {
                    if t.trim() == "any" {
                        return Ok(super::rules::Orientations::Any(super::rules::AnyWord::Any));
                    }
                    t.split(',')
                        .map(|a| {
                            let a = a.trim();
                            let a = a
                                .strip_suffix("deg")
                                .or_else(|| a.strip_suffix('°'))
                                .unwrap_or(a);
                            scaled(a, 3).filter(|m| *m < 360_000).ok_or_else(|| {
                                invalid(
                                    "orientations is any, or angles in degrees under 360 (0,90,180,270)",
                                    key,
                                )
                            })
                        })
                        .collect::<Result<Vec<i64>>>()
                        .map(super::rules::Orientations::List)
                })
                .transpose()?;
        }
        ("polarised_same", v) => {
            s.polarised_same = v
                .map(|t| match t.trim() {
                    "true" => Ok(true),
                    "false" => Ok(false),
                    _ => Err(invalid("polarised_same is true or false", key)),
                })
                .transpose()?;
        }
        ("sides", v) => {
            s.sides = v
                .map(|t| {
                    // Written out, top first: an empty list allows no side,
                    // and `judge` refuses one (#2217).
                    use super::file::PlacementSide::{Bottom, Top};
                    let mut on = [false; 2];
                    for w in t.split(',').map(str::trim) {
                        match w {
                            "both" => on = [true; 2],
                            "top" => on[0] = true,
                            "bottom" => on[1] = true,
                            _ => return Err(invalid("sides is top, bottom or both", key)),
                        }
                    }
                    let sides = [Top, Bottom].into_iter().zip(on);
                    Ok(sides.filter(|(_, on)| *on).map(|(s, _)| s).collect())
                })
                .transpose()?;
        }
        ("under_parts", v) => {
            s.under_parts = v
                .map(|t| {
                    serde_json::from_value(json!(t.trim()))
                        .map_err(|_| invalid("under_parts is allow, warn or forbid", key))
                })
                .transpose()?;
        }
        (k, _) => return Err(unknown(k)),
    }
    Ok(())
}

/// A non-negative decimal with at most `digits` places, times 10^digits
/// (`22.5` at 3 is 22 500): read exactly, with no float.
fn scaled(t: &str, digits: u32) -> Option<i64> {
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if (whole.is_empty() && frac.is_empty())
        || frac.len() > digits as usize
        || !whole
            .chars()
            .chain(frac.chars())
            .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let w: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let f: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse().ok()?
    };
    let pad = 10i64.pow(digits - frac.len() as u32);
    w.checked_mul(10i64.pow(digits))?.checked_add(f * pad)
}

/// `true` or `false` (ryueda 16.B's `mask.none`, `paste.none`).
fn boolean(t: &str, key: &str) -> Result<bool> {
    match t.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(invalid(format!("{key} is true or false"), key)),
    }
}

/// A paste ratio (ryueda 16.B): a signed percentage with up to four
/// decimals (`-10%`, `-12.5%`) or millionths (`-100000`, `-100000ppm`),
/// read with integers.
fn ratio(t: &str) -> Result<i64> {
    let bad = || {
        invalid(
            "paste.ratio is a percentage (-10%) or ppm (-100000)",
            "paste.ratio",
        )
    };
    let t = t.trim();
    let Some(pct) = t.strip_suffix('%') else {
        return t
            .strip_suffix("ppm")
            .unwrap_or(t)
            .trim()
            .parse::<i64>()
            .map_err(|_| bad());
    };
    let pct = pct.trim();
    let (neg, digits) = match pct.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, pct),
    };
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
    if (whole.is_empty() && frac.is_empty())
        || frac.len() > 4
        || !whole
            .chars()
            .chain(frac.chars())
            .all(|c| c.is_ascii_digit())
    {
        return Err(bad());
    }
    let w: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().map_err(|_| bad())?
    };
    let f: i64 = format!("{frac:0<4}").parse().map_err(|_| bad())?;
    let v = w
        .checked_mul(10_000)
        .and_then(|x| x.checked_add(f))
        .ok_or_else(bad)?;
    Ok(if neg { -v } else { v })
}

fn write(session: &mut Session, id: &Id, f: &RulesFile, what: &str) -> Result<()> {
    let mut w = Writes::default();
    if *f == RulesFile::default() {
        w.delete(path(id));
    } else {
        w.put(path(id), f, RULES_KIND);
    }
    commit(session, what, w)
}

/// `board.rules.show`: the file as written and the rules resolved.
pub fn show(p: &Project, board: &str, builtin: bool) -> Result<Value> {
    let b = find(p, board)?;
    let r = rules::of(p, b)?;
    let file = match &b.rules {
        None => Value::Null,
        Some(l) => {
            serde_json::to_value(l.item.as_ref().map_err(Clone::clone)?).expect("serialises")
        }
    };
    let mut out = json!({"board": format!("board/{}", b.id), "revision": b.revision, "path": path(&b.id), "file": file, "rules": r.to_json(),
           "floors": rules::floors(&r.preset).into_iter().map(|(k, v)| (k.to_owned(), json!(v))).collect::<serde_json::Map<String, Value>>()});
    if builtin {
        out["builtin"] = json!([rules::builtin_rule()]);
    }
    Ok(out)
}

/// `board.rules.set` and `board.rules.unset`: keys set (`key=value`) or
/// removed on the defaults or a class; a class left empty goes, and an
/// empty file is deleted. The write is refused when it adds a fault (a
/// value under the preset, a class the design lacks).
pub fn set(
    session: &mut Session,
    board: &str,
    class: Option<&str>,
    pairs: &[String],
    unset: bool,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = find(p, board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    let id = b.id.clone();
    board_of(b)?;
    let mut f = file_of(b)?;
    if pairs.is_empty() {
        return Err(invalid(
            if unset {
                "give the keys to remove"
            } else {
                "give key=value pairs"
            },
            "set",
        ));
    }
    for kv in pairs {
        let (k, v) = if unset {
            (kv.as_str(), None)
        } else {
            let (k, v) = kv
                .split_once('=')
                .ok_or_else(|| invalid(format!("{kv} isn't key=value"), "set"))?;
            (k, Some(v))
        };
        match k.strip_prefix("match_groups.") {
            Some(g) => group(&mut f, class, g, v)?,
            None => apply(set_of(&mut f, class)?, k, v, unit)?,
        }
    }
    f.classes.retain(|_, s| !s.is_empty());
    let before = super::drc::before(session, &id);
    write(session, &id, &f, &format!("board {id} rules"))?;
    let mut v = show(session.project(), id.as_str(), false)?;
    v["drc"] = super::drc::delta(session, &id, before);
    let p = session.project();
    let b = &p.boards[&id];
    let w = overridden_warnings(&rules::of(p, b)?, b);
    if !w.is_empty() {
        v["warnings"] = json!(w);
    }
    Ok(v)
}

/// `match_groups.<ID>=JSON` (ryueda 16.F): a board's match group, set
/// whole from its JSON (`nets`, `pairs`, `tolerance_nm`, `tolerance_ps`)
/// or, unset, removed; never a class's.
fn group(f: &mut RulesFile, class: Option<&str>, id: &str, value: Option<&str>) -> Result<()> {
    let key = format!("match_groups.{id}");
    if class.is_some() {
        return Err(invalid(
            "match groups are the board's: leave out --class",
            &key,
        ));
    }
    let id = Id::parse(id, "group")?;
    match value {
        None => {
            f.match_groups.remove(&id);
        }
        Some(v) => {
            let g: rules::MatchGroup = serde_json::from_str(v).map_err(|e| {
                invalid(
                    format!(
                        "{key} is a JSON object of nets, pairs, tolerance_nm, tolerance_ps and vias_match: {e}"
                    ),
                    &key,
                )
            })?;
            f.match_groups.insert(id, g);
        }
    }
    Ok(())
}

/// The `rule_overridden` warnings for every set `pair.width` the
/// impedance solve gives way (ryueda 15.E, #1266), and every thermal gap
/// and spoke set that a pour's own limits raise (#2677).
fn overridden_warnings(r: &rules::Rules, b: &super::load::BoardFiles) -> Vec<Value> {
    let pairs = r.overridden().into_iter().map(|o| {
        let layer = super::file::CopperLayer::at(o.layer, r.copper).short();
        serde_json::to_value(o.warning(&layer)).unwrap_or(Value::Null)
    });
    let pours = (b.pours.iter())
        .filter_map(|(id, l)| Some((id, l.item.as_ref().ok()?)))
        .flat_map(|(id, p)| thermal_warnings(r, &b.id, id, p));
    pairs.chain(pours).collect()
}

/// What `p`'s limits raise of the thermals asked of it, as warnings.
pub(super) fn thermal_warnings(
    r: &rules::Rules,
    board: &Id,
    id: &Id,
    p: &super::pour::Pour,
) -> Vec<Value> {
    r.thermal_overridden(&format!("{board}:pour/{id}"), p)
        .into_iter()
        .map(|e| serde_json::to_value(e).unwrap_or(Value::Null))
        .collect()
}

fn query_of(v: &Value, param: &str) -> Result<crate::query::Query> {
    serde_json::from_value(v.clone())
        .map_err(|e| invalid(format!("{param} isn't a query: {e}"), param))
}

fn commit_rules(
    session: &mut Session,
    id: &Id,
    f: &RulesFile,
    rule: Option<&Id>,
    what: &str,
) -> Result<Value> {
    let before = super::drc::before(session, id);
    write(session, id, f, what)?;
    let mut v = show(session.project(), id.as_str(), false)?;
    v["drc"] = super::drc::delta(session, id, before);
    // #2837: of the rule written, whether or not it was so before.
    if let Some(rule) = rule.filter(|_| !session.batching)
        && let Ok(c) = session.board_check(id)
    {
        let mut w: Vec<Value> = (c.findings.iter())
            .filter(|f| f.code == Code::RuleScopeEmpty && f.details["rule"] == rule.as_str())
            .map(|f| json!({"code": f.code, "message": f.message, "details": f.details}))
            .collect();
        w.extend(raised_by(&c.shapes, rule));
        if !w.is_empty() {
            v["warnings"] = json!(w);
        }
    }
    Ok(v)
}

/// What each pour raises of the thermal gap and spokes the scoped rule
/// `rule` asks (#2677): one `rule_overridden` warning a pour and field.
fn raised_by(s: &super::shapes::BoardShapes, rule: &Id) -> Vec<Value> {
    let source = format!("rule:{rule}");
    let mut out = Vec::new();
    for p in &s.pours {
        let me = format!("{}:pour/{}", s.id, p.id);
        for (key, flag, gap) in [
            ("connect.gap", "clearance", true),
            ("connect.spoke", "min-width", false),
        ] {
            let raised = (p.thermals.iter())
                .filter_map(|t| if gap { &t.gap_raised } else { &t.spoke_raised }.as_ref())
                .find(|r| r.asked.source == source);
            out.extend(raised.map(|r| json!(r.warning(key, flag, &me, &p.net))));
        }
    }
    out
}

fn open(
    session: &mut Session,
    board: &str,
    expected: Option<&str>,
) -> Result<(Id, RulesFile, crate::units::Unit)> {
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = find(p, board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    board_of(b)?;
    Ok((b.id.clone(), file_of(b)?, unit))
}

/// `board.rules.add`: a scoped rule (ryueda 16.A).
#[allow(clippy::too_many_arguments)]
pub fn add(
    session: &mut Session,
    board: &str,
    rule: &str,
    scope: &Value,
    scope2: Option<&Value>,
    priority: i64,
    label: Option<&str>,
    set: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut f, unit) = open(session, board, expected)?;
    let rid = Id::parse(rule, "rule")?;
    if f.scoped.contains_key(&rid) {
        return Err(invalid(
            format!("board {id} has a rule {rid}: edit it, or take another ID"),
            "id",
        ));
    }
    if set.is_empty() {
        return Err(invalid("give key=value pairs", "set"));
    }
    let mut s = RuleSet::default();
    for kv in set {
        let (k, v) = kv
            .split_once('=')
            .ok_or_else(|| invalid(format!("{kv} isn't key=value"), "set"))?;
        apply(&mut s, k, Some(v), unit)?;
    }
    f.scoped.insert(
        rid.clone(),
        rules::Scoped {
            priority,
            scope: query_of(scope, "scope")?,
            scope2: scope2.map(|q| query_of(q, "scope2")).transpose()?,
            set: s,
            label: label.map(str::to_owned),
        },
    );
    commit_rules(
        session,
        &id,
        &f,
        Some(&rid),
        &format!("board {id} rule {rid}"),
    )
}

/// `board.rules.edit`: a scoped rule's scope, priority, label or keys.
#[allow(clippy::too_many_arguments)]
pub fn edit(
    session: &mut Session,
    board: &str,
    rule: &str,
    scope: Option<&Value>,
    scope2: Option<&Value>,
    no_scope2: bool,
    priority: Option<i64>,
    label: Option<&str>,
    set: &[String],
    unset: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut f, unit) = open(session, board, expected)?;
    let rid = Id::parse(rule, "rule")?;
    let r = f.scoped.get_mut(&rid).ok_or_else(|| {
        Error::new(Code::NotFound, format!("board {id} has no rule {rid}")).with("rule", rule)
    })?;
    if let Some(q) = scope {
        r.scope = query_of(q, "scope")?;
    }
    if let Some(q) = scope2 {
        r.scope2 = Some(query_of(q, "scope2")?);
    }
    if no_scope2 {
        r.scope2 = None;
    }
    if let Some(p) = priority {
        r.priority = p;
    }
    if let Some(l) = label {
        r.label = (!l.is_empty()).then(|| l.to_owned());
    }
    for kv in set {
        let (k, v) = kv
            .split_once('=')
            .ok_or_else(|| invalid(format!("{kv} isn't key=value"), "set"))?;
        apply(&mut r.set, k, Some(v), unit)?;
    }
    for k in unset {
        apply(&mut r.set, k, None, unit)?;
    }
    if r.set.is_empty() {
        return Err(invalid(
            format!("rule {rid} would set nothing: remove it instead"),
            "unset",
        ));
    }
    commit_rules(
        session,
        &id,
        &f,
        Some(&rid),
        &format!("board {id} rule {rid}"),
    )
}

/// `board.rules.remove`: scoped rules by ID.
pub fn remove(
    session: &mut Session,
    board: &str,
    rules: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut f, _) = open(session, board, expected)?;
    for r in rules {
        let rid = Id::parse(r, "rule")?;
        if f.scoped.remove(&rid).is_none() {
            return Err(
                Error::new(Code::NotFound, format!("board {id} has no rule {rid}")).with("rule", r),
            );
        }
    }
    commit_rules(session, &id, &f, None, &format!("board {id} rules removed"))
}

/// `board.rules.severity`: `CODE=error|warning|off`, or `CODE=default`.
pub fn severity(
    session: &mut Session,
    board: &str,
    pairs: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut f, _) = open(session, board, expected)?;
    if pairs.is_empty() {
        return Err(invalid("give CODE=LEVEL pairs", "severity"));
    }
    for kv in pairs {
        let (c, l) = kv
            .split_once('=')
            .ok_or_else(|| invalid(format!("{kv} isn't CODE=LEVEL"), "severity"))?;
        match l {
            "default" => {
                f.severity.remove(c);
            }
            _ => {
                let level: rules::Level = serde_json::from_value(json!(l)).map_err(|_| {
                    invalid(
                        format!("{l} isn't error, warning, off or default"),
                        "severity",
                    )
                })?;
                // #1746: DRC's codes only; another's would do nothing.
                let code: crate::error::Code = serde_json::from_value(json!(c))
                    .map_err(|_| invalid(format!("{c} isn't a code"), "severity"))?;
                if super::lint::is_lint(code) {
                    return Err(invalid(
                        format!(
                            "{c} is board lint's: `ryueda board lint configure --severity {c}=LEVEL` sets it"
                        ),
                        "severity",
                    ));
                }
                if !super::drc::RAISES.contains(&code) {
                    return Err(invalid(
                        format!("{c} isn't a code DRC raises: a board's severity sets DRC's codes only (`ryueda errors` lists every code)"),
                        "severity",
                    )
                    .with("codes", rules::severable()));
                }
                f.severity.insert(c.to_owned(), level);
            }
        }
    }
    commit_rules(session, &id, &f, None, &format!("board {id} severities"))
}

/// The nets a reference's copper claims: a pad's, a track's, a via's, or
/// `net:<name>`'s own.
/// The hole a reference names (ryueda 23.D): a pad's or a via's by
/// `#hole`, a board hole by its own reference, an unplated pad by its
/// name; with its full reference.
fn hole_of<'a>(
    s: &'a super::shapes::BoardShapes,
    board: &str,
    r: &str,
) -> Option<(String, &'a super::shapes::HoleInfo)> {
    if r.starts_with("net:") {
        return None;
    }
    let full = if r.contains(':') {
        r.to_owned()
    } else {
        format!("{board}:{r}")
    };
    if let Some(owner) = full.strip_suffix("#hole") {
        return s
            .holes
            .iter()
            .find(|h| h.owner == owner)
            .map(|h| (full.clone(), h));
    }
    let h = s.holes.iter().find(|h| {
        h.owner == full
            && match h.of {
                super::shapes::HoleOf::Hole(_) => true,
                super::shapes::HoleOf::Pad { .. } => !s.pads.iter().any(|p| p.reference == full),
                super::shapes::HoleOf::Via(_) => false,
            }
    })?;
    Some((full, h))
}

fn nets_of(
    s: &super::shapes::BoardShapes,
    board: &str,
    r: &str,
) -> Option<(String, Option<String>)> {
    let full = if r.contains(':') && !r.starts_with("net:") {
        r.to_owned()
    } else {
        format!("{board}:{r}")
    };
    if let Some(n) = r.strip_prefix("net:") {
        return Some((r.to_owned(), Some(n.to_owned())));
    }
    if let Some(pd) = s.pads.iter().find(|p| p.reference == full) {
        return Some((full, pd.net.clone()));
    }
    if let Some(t) = s
        .tracks
        .iter()
        .find(|t| full == format!("{board}:track/{}", t.id))
    {
        return Some((full, Some(t.net.clone())));
    }
    if let Some(v) = s
        .vias
        .iter()
        .find(|v| full == format!("{board}:via/{}", v.id))
    {
        return Some((full, Some(v.net.clone())));
    }
    None
}

/// What a rule's query can know of a reference (ryueda 16.A): its kind,
/// its layer when it is on one, and its part's occurrence.
struct Facts {
    kind: Option<crate::query::Kind>,
    layer: Option<String>,
    occ: Option<String>,
}

fn facts_of(s: &super::shapes::BoardShapes, board: &str, full: &str) -> Facts {
    use crate::query::Kind;
    if let Some(pd) = s.pads.iter().find(|p| p.reference == full) {
        let layer = match (pd.top, pd.bottom, pd.inner) {
            (true, false, false) => Some("top".to_owned()),
            (false, true, false) => Some("bottom".to_owned()),
            _ => None,
        };
        return Facts {
            kind: Some(pd.kind()),
            layer,
            occ: Some(pd.occurrence.clone()),
        };
    }
    if let Some(t) = s
        .tracks
        .iter()
        .find(|t| full == format!("{board}:track/{}", t.id))
    {
        return Facts {
            kind: Some(Kind::Track),
            layer: Some(t.layer.short()),
            occ: None,
        };
    }
    if s.vias
        .iter()
        .any(|v| full == format!("{board}:via/{}", v.id))
    {
        return Facts {
            kind: Some(Kind::Via),
            layer: None,
            occ: None,
        };
    }
    Facts {
        kind: None,
        layer: None,
        occ: None,
    }
}

/// A reference's subject, from its net and facts.
fn subject_of_facts<'a>(
    r: &'a rules::Rules,
    net: &'a Option<String>,
    f: &'a Facts,
) -> crate::query::Subject<'a> {
    let mut sub = r.subject_net(net.as_deref());
    sub.kind = f.kind;
    sub.layer = f.layer.as_deref();
    if let Some(pf) = f.occ.as_ref().and_then(|o| r.parts.get(o)) {
        sub.part = pf.refdes.as_deref();
        sub.footprint = pf.footprint.as_deref();
        sub.category = pf.category.as_deref();
        sub.part_classes = Some(&pf.classes);
    }
    sub
}

/// An explained field: its name, and whether a set holds it.
type Explained = (&'static str, fn(&RuleSet) -> bool);

/// The scoped rules a subject meets, highest first: whether each applies
/// (`yes`, `no`, or `depends` on a fact the reference doesn't fix) and
/// which of the explained fields each won.
fn scoped_json(r: &rules::Rules, sub: &crate::query::Subject) -> Vec<Value> {
    let fields: [Explained; 35] = [
        ("clearance_nm", |s| s.clearance_nm.is_some()),
        ("track_width_nm", |s| s.track_width_nm.is_some()),
        ("edge_clearance_nm", |s| s.edge_clearance_nm.is_some()),
        ("hole_clearance_nm", |s| s.hole_clearance_nm.is_some()),
        ("via", |s| s.via.is_some()),
        // ryueda 16.D.
        ("acute_angle_min_mdeg", |s| s.acute_angle_min_mdeg.is_some()),
        ("copper_sliver_min_nm", |s| s.copper_sliver_min_nm.is_some()),
        ("layer_pairs", |s| s.layer_pairs.is_some()),
        ("edge_clearance_by", |s| s.edge_clearance_by.is_some()),
        ("smd_to_corner_nm", |s| s.smd_to_corner_nm.is_some()),
        ("smd_neck", |s| s.smd_neck.is_some()),
        ("smd_entry", |s| s.smd_entry.is_some()),
        ("smd_to_plane_max_nm", |s| s.smd_to_plane_max_nm.is_some()),
        ("neck", |s| s.neck.is_some()),
        // ryueda 16.E.
        ("component_spacing", |s| s.component_spacing.is_some()),
        ("orientations", |s| s.orientations.is_some()),
        ("polarised_same", |s| s.polarised_same.is_some()),
        ("sides", |s| s.sides.is_some()),
        ("under_parts", |s| s.under_parts.is_some()),
        // ryueda 16.F.
        ("layers_allowed", |s| s.layers_allowed.is_some()),
        ("via_styles", |s| s.via_styles.is_some()),
        ("vias_max", |s| s.vias_max.is_some()),
        ("corners", |s| s.corners.is_some()),
        ("topology", |s| s.topology.is_some()),
        ("stub_max", |s| s.stub_max_nm.is_some()),
        ("exposed_max", |s| s.exposed_max_nm.is_some()),
        ("parallel", |s| s.parallel.is_some()),
        ("via_stub_max", |s| s.via_stub_max_nm.is_some()),
        ("creepage", |s| s.creepage_nm.is_some()),
        ("layer_clearance", |s| s.layer_clearance_nm.is_some()),
        ("routing_priority", |s| s.routing_priority.is_some()),
        // ryueda 16.G.
        ("testpoint_pads", |s| s.testpoint_pads.is_some()),
        ("testpoint", |s| s.testpoint.is_some()),
        ("testpoint_required", |s| s.testpoint_required.is_some()),
        ("testpoint_max", |s| s.testpoint_max.is_some()),
    ];
    let mut taken: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    r.order
        .iter()
        .filter(|(_, x)| x.scope2.is_none())
        .map(|(rid, x)| {
            let applies = match x.scope.eval(sub) {
                Some(true) => "yes",
                Some(false) => "no",
                None => "depends",
            };
            let won: Vec<&str> = if applies == "yes" {
                fields
                    .iter()
                    .filter(|(f, has)| has(&x.set) && taken.insert(f))
                    .map(|(f, _)| *f)
                    .collect()
            } else {
                Vec::new()
            };
            json!({"id": rid, "priority": x.priority, "applies": applies, "won": won})
        })
        .collect()
}

/// `board.rules.explain`: each reference's net and class with the rules
/// that apply to it and where each came from; for two, the pair's
/// clearance and the side that set it.
pub fn explain(session: &mut Session, board: &str, refs: &[String]) -> Result<Value> {
    if refs.is_empty() || refs.len() > 2 {
        return Err(invalid("give one reference or two", "refs"));
    }
    let id = find(session.project(), board)?.id.clone();
    let refs: Vec<String> = {
        let p = session.project();
        let design = crate::board::cmd::board_of(&p.boards[&id])?.design.clone();
        let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
        super::route::net_refs(p, &design, id.as_str(), &refs)?
    };
    let shapes = session.board_shapes(&id)?;
    let p = session.project();
    let r = rules::of(p, &p.boards[&id])?;
    let mut items = Vec::new();
    let mut nets = Vec::new();
    let mut all_facts = Vec::new();
    for x in &refs {
        // A hole (ryueda 23.D, #1705): its own clearance, its kind's
        // preset floor raised by a hole rule of its net.
        if let Some((full, h)) = hole_of(&shapes, id.as_str(), x) {
            let (kind, net) = super::near::hole_kind_net(&shapes, h);
            let of = [r.subject_hole(h, net.as_deref())];
            items.push(json!({
                "reference": full,
                "kind": "hole",
                "net": net,
                "plated": h.plated,
                "hole_clearance": super::drc::clearance_json(&super::drc::hole_need(&r, kind, false, &of)),
                "inner_hole_clearance": super::drc::clearance_json(&super::drc::hole_need(&r, kind, true, &of)),
            }));
            all_facts.push(facts_of(&shapes, id.as_str(), &full));
            nets.push(net);
            continue;
        }
        let (full, net) = nets_of(&shapes, id.as_str(), x).ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("board {id} has no pad, track, via, hole or net {x}"),
            )
            .with("ref", x)
        })?;
        let class = net.as_ref().and_then(|n| r.class_of.get(n)).cloned();
        let facts = facts_of(&shapes, id.as_str(), &full);
        let sub = subject_of_facts(&r, &net, &facts);
        let mut item = json!({
            "reference": full,
            "net": net,
            "class": class,
            "clearance_nm": r.clearance_for(&sub),
            "track_width_nm": r.track_width_min_for(&sub),
            "edge_clearance_nm": r.edge_clearance_for(&sub),
            "hole_clearance_nm": r.hole_clearance(net.as_deref()),
        });
        // ryueda 23.D: a pad with a hole says its hole's clearance too.
        if let Some(h) = shapes
            .holes
            .iter()
            .find(|h| h.owner == full && matches!(h.of, super::shapes::HoleOf::Pad { .. }))
        {
            item["hole_clearance"] = super::near::hole_clearance_json(&shapes, &r, h);
        }
        // ryueda 16.A: the scoped rules, only when the board has some.
        let scoped = scoped_json(&r, &sub);
        if !scoped.is_empty() {
            item["scoped"] = json!(scoped);
        }
        // 8.C: a controlled or paired net's widths (and gaps) per layer,
        // with their sources; only for such nets, so no answer moves.
        if let Some(n) = net.as_deref()
            && (r.target_of.contains_key(n) || r.pair_of.contains_key(n))
        {
            item["impedance_mohm"] = json!(r.target_of.get(n));
            let layers: serde_json::Map<String, Value> = (0..r.copper)
                .map(|l| {
                    let name = super::file::CopperLayer::at(l, r.copper).short();
                    let v = if let Some((q, pol)) = r.pair_of.get(n) {
                        let pr = r.pair_on(n, l);
                        let mut v = json!({"pair": {"with": q, "polarity": pol}, "width_nm": pr.width,
                               "gap_nm": pr.gap, "via_pitch_nm": pr.via_pitch,
                               "uncoupled_max_nm": pr.uncoupled_max, "skew_max_nm": pr.skew_max});
                        // ryueda 15.E (#1266): the set width the solve gave way.
                        if r.width_overridden(n, l).is_some() {
                            v["overrides"] = json!("pair.width");
                        }
                        v
                    } else {
                        json!({"width_nm": r.track_width_on(Some(n), l)})
                    };
                    (name, v)
                })
                .collect();
            item["layers"] = Value::Object(layers);
            item["impedance_tolerance_ppm"] = json!(r.impedance_tolerance(Some(n)));
        }
        items.push(item);
        nets.push(net);
        all_facts.push(facts);
    }
    let mut v = json!({"board": format!("board/{id}"), "preset": r.preset.name, "items": items});
    if let [a, b] = nets.as_slice() {
        fn side(n: &Option<String>) -> Vec<&str> {
            n.iter().map(String::as_str).collect()
        }
        v["pair"] = json!({"clearance_nm": r.pair_clearance(&side(a), &side(b))});
        // ryueda 16.A: the pair as its items' kinds and rules judge it.
        if r.by_subject() {
            let (sa, sb) = (
                subject_of_facts(&r, a, &all_facts[0]),
                subject_of_facts(&r, b, &all_facts[1]),
            );
            v["pair"]["need"] = json!(r.pair_need(&sa, &sb));
            let pair_rules: Vec<Value> = r
                .order
                .iter()
                .filter_map(|(rid, x)| {
                    let s2 = x.scope2.as_ref()?;
                    let one = |p: &crate::query::Subject, q: &crate::query::Subject| match (
                        x.scope.eval(p),
                        s2.eval(q),
                    ) {
                        (Some(true), Some(true)) => Some(true),
                        (Some(false), _) | (_, Some(false)) => Some(false),
                        _ => None,
                    };
                    let applies = match (one(&sa, &sb), one(&sb, &sa)) {
                        (Some(true), _) | (_, Some(true)) => "yes",
                        (Some(false), Some(false)) => "no",
                        _ => "depends",
                    };
                    Some(json!({"id": rid, "priority": x.priority, "applies": applies}))
                })
                .collect();
            if !pair_rules.is_empty() {
                v["pair"]["pair_rules"] = json!(pair_rules);
            }
        }
    }
    let w = overridden_warnings(&r, &p.boards[&id]);
    if !w.is_empty() {
        v["warnings"] = json!(w);
    }
    Ok(v)
}

/// `board.waive_import`: a waiver for each finding import `import`'s
/// source carried that the board has no worse (ryueda 22.C, #1552), its
/// reason naming the record and its limit the recorded measurement, so a
/// finding that gets worse counts again. Shorts and the other
/// `NOT_WAIVABLE` codes, worse findings and ones already waived are
/// skipped and said.
pub fn waive_import(
    session: &mut Session,
    board: &str,
    import: &str,
    codes: &[String],
    by: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let b = find(p, board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    let id = b.id.clone();
    board_of(b)?;
    let iid = crate::id::Id::parse(import, "import")?;
    let rec = p
        .imports
        .get(&iid)
        .and_then(|l| l.item.as_ref().ok())
        .cloned()
        .ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("no import {import}; `ryueda import list` names them"),
            )
            .with("import", import)
        })?;
    let want: Vec<Code> = codes
        .iter()
        .map(|c| {
            serde_json::from_value::<Code>(json!(c))
                .map_err(|_| invalid(format!("{c} isn't a finding's code"), "code"))
        })
        .collect::<Result<_>>()?;
    let source = rec.entry().unwrap_or("its source").to_owned();
    let reason = format!("carried from {source} (imports/{iid}.json)");
    let carried = rec.findings.clone().unwrap_or_default();
    let recorded: std::collections::BTreeMap<&str, Option<i64>> = carried
        .iter()
        .map(|x| (x.id.as_str(), x.measured))
        .collect();
    let mut f = file_of(b)?;
    let c = session.board_check(&id)?;
    let mut list = c.findings.clone();
    // One on a part whose footprint was swapped since isn't the source's
    // (#1918).
    let swapped = {
        let p = session.project();
        let now = crate::import::carried::parts_now(p, &p.boards[&id]);
        crate::import::carried::swapped(&carried, rec.footprints.as_ref(), &now, &list)
    };
    crate::import::carried::mark_with(&carried, &swapped, &mut list);
    let (mut waived, mut skipped) = (Vec::new(), Vec::new());
    for x in list
        .iter()
        .filter(|x| x.from_source.is_some() && (want.is_empty() || want.contains(&x.code)))
    {
        let why = if rules::NOT_WAIVABLE.contains(&x.code) {
            Some("not_waivable")
        } else if x.from_source == Some(false) {
            Some("worse")
        } else if f.waivers.contains_key(&x.id) {
            Some("waived")
        } else {
            None
        };
        if let Some(why) = why {
            skipped.push(json!({"finding": x.id, "code": x.code, "reason": why}));
            continue;
        }
        f.waivers.insert(
            x.id.clone(),
            rules::Waiver {
                code: x.code,
                refs: x.refs.clone(),
                reason: reason.clone(),
                by: by.to_owned(),
                limit: recorded.get(x.id.as_str()).copied().flatten(),
            },
        );
        waived.push(x.id.clone());
    }
    if waived.is_empty() && skipped.is_empty() {
        return Err(Error::new(
            Code::FindingNotFound,
            format!("board {id} has no finding import {iid}'s source carried"),
        )
        .with("import", iid.as_str()));
    }
    let mut v = if waived.is_empty() {
        show(session.project(), id.as_str(), false)?
    } else {
        let before = super::drc::before(session, &id);
        write(
            session,
            &id,
            &f,
            &format!("board {id} waivers from import {iid}"),
        )?;
        let mut v = show(session.project(), id.as_str(), false)?;
        v["drc"] = super::drc::delta(session, &id, before);
        v
    };
    v["waived"] = json!(waived);
    v["skipped"] = json!(skipped);
    Ok(v)
}

/// `board.waive`: a finding waived with a reason (its measurement kept as
/// the limit), or its waiver removed.
pub fn waive(
    session: &mut Session,
    board: &str,
    finding: &str,
    reason: Option<&str>,
    remove: bool,
    by: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let b = find(p, board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    let id = b.id.clone();
    board_of(b)?;
    let mut f = file_of(b)?;
    if remove {
        if f.waivers.remove(finding).is_none() {
            return Err(Error::new(
                Code::FindingNotFound,
                format!("board {id} has no waiver {finding}"),
            )
            .with("finding", finding));
        }
    } else {
        let reason = reason
            .filter(|r| !r.trim().is_empty())
            .ok_or_else(|| invalid("a waiver needs --reason", "reason"))?;
        let c = session.board_check(&id)?;
        // A channel's finding (ryueda 12.D) or a rail's (12.E) when DRC
        // has none of that ID: both run on demand, so they run here.
        let other;
        let found = match c.findings.iter().find(|x| x.id == finding) {
            Some(f) => f,
            None => {
                let mut more = crate::si::cmd::findings(session, &id)?;
                if !more.iter().any(|x| x.id == finding) {
                    more = crate::board::picmd::findings(session, &id)?;
                }
                other = more;
                other.iter().find(|x| x.id == finding).ok_or_else(|| {
                    Error::new(
                        Code::FindingNotFound,
                        format!(
                            "board {id} has no finding {finding}; `ryueda board drc {id}`, `ryueda board si run {id}` and `ryueda board pi run {id}` list them"
                        ),
                    )
                    .with("finding", finding)
                })?
            }
        };
        if rules::NOT_WAIVABLE.contains(&found.code) {
            return Err(Error::new(
                Code::FindingNotWaivable,
                format!(
                    "{} can't be waived: fix it",
                    json!(found.code).as_str().unwrap_or("")
                ),
            )
            .with("finding", finding));
        }
        let limit = rules::measurement(found.code, &found.details).map(|(v, _)| v);
        f.waivers.insert(
            finding.to_owned(),
            rules::Waiver {
                code: found.code,
                refs: found.refs.clone(),
                reason: reason.to_owned(),
                by: by.to_owned(),
                limit,
            },
        );
    }
    let before = super::drc::before(session, &id);
    write(session, &id, &f, &format!("board {id} waiver"))?;
    let mut v = show(session.project(), id.as_str(), false)?;
    v["drc"] = super::drc::delta(session, &id, before);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ryueda 16.C: the planes' keys set and clear their fields, and
    /// refuse what they can't be.
    #[test]
    fn plane_keys_apply() {
        use crate::board::pour::Connect;
        use crate::board::rules::ReturnPath;
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        for (k, v) in [
            ("connect.style", "none"),
            ("connect.spokes", "3"),
            ("connect.spoke", "0.25"),
            ("connect.gap", "0.3"),
            ("connect.angle", "45"),
            ("plane_clearance", "0.4"),
            ("plane_neck_min", "0.5"),
            ("return_path", "error"),
            ("return_stitch_max", "2"),
        ] {
            apply(&mut s, k, Some(v), mm).unwrap();
        }
        let c = s.connect.unwrap();
        assert_eq!(
            (c.style, c.spokes, c.spoke_nm, c.gap_nm, c.angle),
            (
                Some(Connect::None),
                Some(3),
                Some(250_000),
                Some(300_000),
                Some(45)
            )
        );
        assert_eq!(
            (s.plane_clearance_nm, s.plane_neck_min_nm),
            (Some(400_000), Some(500_000))
        );
        assert_eq!(
            (s.return_path, s.return_stitch_max_nm),
            (Some(ReturnPath::Error), Some(2_000_000))
        );
        for (k, v) in [
            ("connect.spokes", "5"),
            ("connect.angle", "30"),
            ("connect.style", "relief"),
            ("return_path", "maybe"),
        ] {
            let e = apply(&mut s, k, Some(v), mm).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{k}");
        }
        for k in [
            "connect.style",
            "connect.spokes",
            "connect.spoke",
            "connect.gap",
            "connect.angle",
        ] {
            apply(&mut s, k, None, mm).unwrap();
        }
        assert_eq!(s.connect, None);
        for k in KEYS.iter().filter(|k| !k.contains('<')) {
            assert!(
                !matches!(apply(&mut RuleSet::default(), k, None, mm), Err(e) if e.message.contains("isn't a rule")),
                "{k} is listed but not taken"
            );
        }
    }

    /// ryueda 16.D: the copper and SMT pad keys set and clear their
    /// fields, and refuse what they can't be.
    #[test]
    fn copper_and_smt_keys_apply() {
        use crate::board::rules::{EntryAngle, EntryCorners, EntrySides, NeckRule, SmdEntry};
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        for (k, v) in [
            ("acute_angle_min", "60"),
            ("copper_sliver_min", "0.1"),
            ("layer_pairs", "top:in1, top:bottom"),
            ("edge_clearance_by.via", "0.4"),
            ("edge_clearance_by.pour", "0.6"),
            ("smd_to_corner", "0.25"),
            ("smd_neck", "80%"),
            ("smd_entry.sides", "ends"),
            ("smd_to_plane_max", "1.5"),
            ("neck", "width=0.1,length=0.5"),
        ] {
            apply(&mut s, k, Some(v), mm).unwrap_or_else(|e| panic!("{k}: {e:?}"));
        }
        assert_eq!(s.acute_angle_min_mdeg, Some(60_000));
        assert_eq!(s.copper_sliver_min_nm, Some(100_000));
        assert_eq!(
            s.layer_pairs,
            Some(vec![
                ["top".to_owned(), "in1".to_owned()],
                ["top".to_owned(), "bottom".to_owned()]
            ])
        );
        let e = s.edge_clearance_by.unwrap();
        assert_eq!(
            (e.via, e.pour, e.track),
            (Some(400_000), Some(600_000), None)
        );
        assert_eq!(s.smd_to_corner_nm, Some(250_000));
        assert_eq!(s.smd_neck.map(|n| n.width_max_ppm), Some(800_000));
        // One field set over the default: ends, forbid, axis.
        assert_eq!(
            s.smd_entry,
            Some(SmdEntry {
                sides: EntrySides::Ends,
                ..SmdEntry::DEFAULT
            })
        );
        apply(&mut s, "smd_entry.corners", Some("allow"), mm).unwrap();
        apply(&mut s, "smd_entry.angle", Some("any"), mm).unwrap();
        assert_eq!(
            s.smd_entry,
            Some(SmdEntry {
                sides: EntrySides::Ends,
                corners: EntryCorners::Allow,
                angle: EntryAngle::Any,
            })
        );
        assert_eq!(s.smd_to_plane_max_nm, Some(1_500_000));
        assert_eq!(
            s.neck,
            Some(NeckRule {
                width_min_nm: 100_000,
                length_max_nm: 500_000
            })
        );
        apply(&mut s, "acute_angle_min", Some("22.5deg"), mm).unwrap();
        assert_eq!(s.acute_angle_min_mdeg, Some(22_500));
        apply(&mut s, "smd_neck", Some("750000ppm"), mm).unwrap();
        assert_eq!(s.smd_neck.map(|n| n.width_max_ppm), Some(750_000));
        for (k, v) in [
            ("acute_angle_min", "wide"),
            ("layer_pairs", "top"),
            ("layer_pairs", "top:"),
            ("edge_clearance_by.board", "1"),
            ("smd_neck", "a lot"),
            ("smd_entry.sides", "corners"),
            ("smd_entry.colour", "red"),
            ("neck", "width=0.1"),
        ] {
            let e = apply(&mut s, k, Some(v), mm).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{k}={v}");
        }
        for k in [
            "acute_angle_min",
            "copper_sliver_min",
            "layer_pairs",
            "edge_clearance_by.via",
            "edge_clearance_by.pour",
            "smd_to_corner",
            "smd_neck",
            "smd_entry.sides",
            "smd_entry.corners",
            "smd_entry.angle",
            "smd_to_plane_max",
            "neck",
        ] {
            apply(&mut s, k, None, mm).unwrap();
        }
        assert_eq!(s, RuleSet::default());
    }

    #[test]
    fn placement_keys_read_their_values() {
        use super::super::file::PlacementSide;
        use super::super::rules::{ComponentSpacing, Orientations, UnderParts};
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        for (k, v) in [
            (
                "component_spacing",
                "side=0.5,end=0.6,side_end=0.4,vertical=1",
            ),
            ("orientations", "0, 90deg, 180"),
            ("polarised_same", "true"),
            ("sides", "top"),
            ("under_parts", "forbid"),
        ] {
            apply(&mut s, k, Some(v), mm).unwrap_or_else(|e| panic!("{k}: {e:?}"));
        }
        assert_eq!(
            s.component_spacing,
            Some(ComponentSpacing {
                side_nm: 500_000,
                end_nm: 600_000,
                side_end_nm: 400_000,
                vertical_nm: Some(1_000_000),
            })
        );
        assert_eq!(
            s.orientations,
            Some(Orientations::List(vec![0, 90_000, 180_000]))
        );
        assert_eq!(s.polarised_same, Some(true));
        assert_eq!(s.sides, Some(vec![PlacementSide::Top]));
        assert_eq!(s.under_parts, Some(UnderParts::Forbid));
        apply(&mut s, "component_spacing", Some("0.3"), mm).unwrap();
        assert_eq!(
            s.component_spacing
                .map(|c| (c.side_nm, c.end_nm, c.side_end_nm)),
            Some((300_000, 300_000, 300_000))
        );
        apply(&mut s, "orientations", Some("any"), mm).unwrap();
        assert!(matches!(s.orientations, Some(Orientations::Any(_))));
        // #2217: both sides are listed, and a rules file with them is good,
        // the board's and a scoped rule's.
        for v in ["both", "top,bottom", "bottom, top", "top,both"] {
            apply(&mut s, "sides", Some(v), mm).unwrap();
            assert_eq!(
                s.sides,
                Some(vec![PlacementSide::Top, PlacementSide::Bottom]),
                "{v}"
            );
            let sides = json!({"sides": s.sides});
            let file = json!({"defaults": sides, "scoped": {"r": {
                "priority": 7, "scope": {"part": "C*"}, "set": sides}}});
            let file: super::super::rules::RulesFile = serde_json::from_value(file).unwrap();
            let none = Default::default();
            let faults = super::super::rules::judge(&file, &super::super::preset::JLC_2L, &none, 2);
            assert!(faults.is_empty(), "{v}: {faults:?}");
        }
        for (k, v) in [
            ("component_spacing", "side=0.5"),
            ("orientations", "400"),
            ("polarised_same", "yes"),
            ("sides", "left"),
            ("under_parts", "never"),
        ] {
            let e = apply(&mut s, k, Some(v), mm).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{k}={v}");
        }
        for k in [
            "component_spacing",
            "orientations",
            "polarised_same",
            "sides",
            "under_parts",
        ] {
            apply(&mut s, k, None, mm).unwrap();
        }
        assert_eq!(s, RuleSet::default());
    }

    #[test]
    fn silk_keys_read_their_values() {
        use crate::board::rules::{Orientation, SilkTextRule};
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        for (k, v) in [
            ("silk_to_mask", "0.2"),
            ("silk_to_via", "0.1"),
            ("silk_to_silk", "0.05"),
            ("silk_to_edge", "0.3"),
            ("silk_text.height_min", "0.8"),
            ("silk_text.stroke_min", "0.12"),
            ("designator_orientation", "four"),
        ] {
            apply(&mut s, k, Some(v), mm).unwrap();
        }
        assert_eq!(s.silk_to_mask_nm, Some(200_000));
        assert_eq!(s.silk_to_via_nm, Some(100_000));
        assert_eq!(s.silk_to_silk_nm, Some(50_000));
        assert_eq!(s.silk_to_edge_nm, Some(300_000));
        assert_eq!(
            s.silk_text,
            Some(SilkTextRule {
                height_min_nm: Some(800_000),
                stroke_min_nm: Some(120_000)
            })
        );
        assert_eq!(s.designator_orientation, Some(Orientation::Four));
        for (k, v) in [("designator_orientation", "three"), ("silk_text.size", "1")] {
            assert_eq!(
                apply(&mut s, k, Some(v), mm).unwrap_err().code,
                Code::InvalidParam,
                "{k}"
            );
        }
        for k in [
            "silk_to_mask",
            "silk_to_via",
            "silk_to_silk",
            "silk_to_edge",
            "silk_text.height_min",
            "silk_text.stroke_min",
            "designator_orientation",
        ] {
            apply(&mut s, k, None, mm).unwrap();
        }
        assert_eq!(s, RuleSet::default());
    }

    #[test]
    fn mask_and_paste_keys_read_their_values() {
        use crate::board::rules::{MaskRule, PasteRule, ViaMask};
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "mask.expansion", Some("-0.01"), mm).unwrap();
        apply(&mut s, "mask.none", Some("true"), mm).unwrap();
        apply(&mut s, "paste.margin", Some("-0.02"), mm).unwrap();
        apply(&mut s, "paste.ratio", Some("-10%"), mm).unwrap();
        apply(&mut s, "paste.none", Some("false"), mm).unwrap();
        apply(&mut s, "via_mask", Some("untented"), mm).unwrap();
        apply(&mut s, "mask_sliver_min", Some("0.12"), mm).unwrap();
        assert_eq!(
            s.mask,
            Some(MaskRule {
                expansion_nm: Some(-10_000),
                none: Some(true)
            })
        );
        assert_eq!(
            s.paste,
            Some(PasteRule {
                margin_nm: Some(-20_000),
                ratio_ppm: Some(-100_000),
                none: Some(false)
            })
        );
        assert_eq!(s.via_mask, Some(ViaMask::Untented));
        assert_eq!(s.mask_sliver_min_nm, Some(120_000));
        apply(&mut s, "paste.ratio", Some("-12.5%"), mm).unwrap();
        assert_eq!(s.paste.unwrap().ratio_ppm, Some(-125_000));
        apply(&mut s, "paste.ratio", Some("-50000ppm"), mm).unwrap();
        assert_eq!(s.paste.unwrap().ratio_ppm, Some(-50_000));
        for (k, v) in [
            ("via_mask", "open"),
            ("paste.ratio", "ten"),
            ("mask.none", "yes"),
            ("mask.width", "1"),
        ] {
            let e = apply(&mut s, k, Some(v), mm).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{k}={v}");
        }
        for k in [
            "mask.expansion",
            "mask.none",
            "paste.margin",
            "paste.ratio",
            "paste.none",
            "via_mask",
            "mask_sliver_min",
        ] {
            apply(&mut s, k, None, mm).unwrap();
        }
        assert_eq!(s, RuleSet::default());
    }

    #[test]
    fn fanout_keys_read_their_values() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "fanout.direction", Some("out"), mm).unwrap();
        apply(&mut s, "fanout.stub_max", Some("1.5"), mm).unwrap();
        apply(&mut s, "fanout.pads", Some("ALL"), mm).unwrap();
        assert_eq!(
            s.fanout,
            Some(FanoutRule {
                direction: Some(FanoutDirection::Out),
                stub_max_nm: Some(1_500_000),
                pads: Some(FanoutPads::All),
            })
        );
        apply(&mut s, "layer.bottom.fanout.direction", Some("in"), mm).unwrap();
        assert_eq!(
            s.layers["bottom"].fanout.unwrap().direction,
            Some(FanoutDirection::In)
        );
        for (k, v) in [
            ("fanout.direction", "sideways"),
            ("fanout.pads", "bga"),
            ("fanout.width", "1"),
            ("layer.in1.fanout.direction", "out"),
        ] {
            let e = apply(&mut s, k, Some(v), mm).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{k}={v}");
        }
        for k in ["fanout.direction", "fanout.stub_max", "fanout.pads"] {
            apply(&mut s, k, None, mm).unwrap();
        }
        apply(&mut s, "layer.bottom.fanout.direction", None, mm).unwrap();
        assert_eq!(s, RuleSet::default());
    }

    #[test]
    fn explain_lists_each_scoped_rule_and_which_field_it_won() {
        use serde_json::json;
        let (_d, mut s, id) = crate::board::shapes::tests::placed_session();
        add(
            &mut s,
            id.as_str(),
            "lo",
            &json!({"everything": true}),
            None,
            1,
            None,
            &["clearance=0.15mm".into(), "track_width=0.2mm".into()],
            None,
        )
        .unwrap();
        add(
            &mut s,
            id.as_str(),
            "hi",
            &json!({"part": "R1"}),
            None,
            9,
            None,
            &["clearance=0.3mm".into()],
            None,
        )
        .unwrap();
        add(
            &mut s,
            id.as_str(),
            "lay",
            &json!({"layer": ["top"]}),
            None,
            5,
            None,
            &["clearance=0.25mm".into()],
            None,
        )
        .unwrap();
        let v = explain(&mut s, id.as_str(), &["R1/1".into()]).unwrap();
        let item = &v["items"][0];
        let rules = item["scoped"].as_array().unwrap();
        let ids: Vec<&str> = rules.iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["hi", "lay", "lo"], "highest first: {v}");
        assert_eq!(rules[0]["applies"], "yes");
        assert_eq!(rules[0]["won"], json!(["clearance_nm"]));
        assert_eq!(rules[1]["applies"], "yes", "a pad is on its layer");
        assert_eq!(rules[2]["won"], json!(["track_width_nm"]), "{v}");
        assert_eq!(item["clearance_nm"]["source"], "rule:hi");
    }

    #[test]
    fn scoped_rules_are_added_edited_and_removed() {
        use serde_json::json;
        let (_d, mut s, id) = crate::board::shapes::tests::placed_session();
        let v = add(
            &mut s,
            id.as_str(),
            "fine",
            &json!({"part": "R1"}),
            None,
            10,
            Some("R1 apart"),
            &["clearance=0.2mm".into()],
            None,
        )
        .unwrap();
        assert_eq!(
            v["file"]["scoped"]["fine"]["set"]["clearance_nm"], 200_000,
            "{v}"
        );
        assert_eq!(v["file"]["scoped"]["fine"]["label"], "R1 apart");
        let e = add(
            &mut s,
            id.as_str(),
            "again",
            &json!({"net": "*"}),
            None,
            10,
            None,
            &["clearance=0.2mm".into()],
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument, "a repeated priority");
        let e = add(
            &mut s,
            id.as_str(),
            "fine",
            &json!({"net": "*"}),
            None,
            11,
            None,
            &["clearance=0.2mm".into()],
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "an ID taken");
        let v = edit(
            &mut s,
            id.as_str(),
            "fine",
            None,
            None,
            false,
            Some(20),
            None,
            &["track_width=0.3mm".into()],
            &["clearance".into()],
            None,
        )
        .unwrap();
        let r = &v["file"]["scoped"]["fine"];
        assert_eq!(
            (
                r["priority"].as_i64(),
                r["set"]["track_width_nm"].as_i64(),
                r["set"].get("clearance_nm")
            ),
            (Some(20), Some(300_000), None),
            "{v}"
        );
        let v = severity(&mut s, id.as_str(), &["silk_ref_overlap=off".into()], None).unwrap();
        assert_eq!(v["file"]["severity"]["silk_ref_overlap"], "off");
        let v = severity(
            &mut s,
            id.as_str(),
            &["silk_ref_overlap=default".into()],
            None,
        )
        .unwrap();
        assert!(v["file"].get("severity").is_none(), "{v}");
        let v = remove(&mut s, id.as_str(), &["fine".into()], None).unwrap();
        assert!(v["file"].is_null(), "an emptied file goes: {v}");
    }

    #[test]
    fn pi_keys_read_their_values() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "pi.sources", Some("L1/2, C1/1"), mm).unwrap();
        apply(&mut s, "pi.loads", Some("J4/2=3 A,U1/2"), mm).unwrap();
        apply(&mut s, "pi.drop_max", Some("2%"), mm).unwrap();
        apply(&mut s, "pi.rise_max", Some("20 °C"), mm).unwrap();
        apply(&mut s, "pi.temperature", Some("45C"), mm).unwrap();
        apply(&mut s, "pi.decoupling_loop_max", Some("8mm"), mm).unwrap();
        let r = s.pi.clone().unwrap();
        assert_eq!(r.sources, ["L1/2", "C1/1"]);
        assert_eq!(r.loads, ["J4/2=3 A", "U1/2"]);
        assert_eq!(
            (
                r.drop_max_ppm,
                r.rise_max_mc,
                r.temperature_mc,
                r.decoupling_loop_max_nm
            ),
            (Some(20_000), Some(20_000), Some(45_000), Some(8_000_000))
        );
        for (k, v) in [
            ("pi.sources", "L1/2=3 A"),
            ("pi.loads", "J4"),
            ("pi.loads", "J4/2=3 V"),
            ("pi.loads", "J4/2=0 A"),
            ("pi.rise_max", "hot"),
        ] {
            let e = apply(&mut s, k, Some(v), mm).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{k}={v}");
        }
        // Unset, one by one, and the rule goes when it is empty.
        for k in [
            "pi.sources",
            "pi.loads",
            "pi.drop_max",
            "pi.rise_max",
            "pi.temperature",
            "pi.decoupling_loop_max",
        ] {
            apply(&mut s, k, None, mm).unwrap();
        }
        assert_eq!(s.pi, None);
    }

    /// ryueda 16.F: `layers_allowed` takes layers by commas, and clears.
    #[test]
    fn layers_allowed_applies() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "layers_allowed", Some("top, in2"), mm).unwrap();
        assert_eq!(
            s.layers_allowed,
            Some(vec!["top".to_owned(), "in2".to_owned()])
        );
        apply(&mut s, "layers_allowed", None, mm).unwrap();
        assert_eq!(s.layers_allowed, None);
    }

    /// ryueda 16.F: `corners` takes a style and its lengths, and clears.
    #[test]
    fn corners_applies() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "corners", Some("45,setback=0.2"), mm).unwrap();
        let c = s.corners.unwrap();
        assert_eq!(c.style, rules::CornerStyle::Deg45);
        assert_eq!(c.setback_min_nm, Some(200_000));
        apply(&mut s, "corners", Some("arc, radius=1mm"), mm).unwrap();
        assert_eq!(s.corners.unwrap().radius_min_nm, Some(1_000_000));
        assert!(apply(&mut s, "corners", Some("30"), mm).is_err());
        assert!(apply(&mut s, "corners", Some("45,chamfer=1"), mm).is_err());
        apply(&mut s, "corners", None, mm).unwrap();
        assert_eq!(s.corners, None);
    }

    /// ryueda 16.F: `topology` takes a kind and a schedule after a
    /// semicolon, and clears.
    #[test]
    fn topology_applies() {
        use super::super::topology::Kind;
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "topology", Some("star"), mm).unwrap();
        assert_eq!(s.topology.as_ref().unwrap().kind, Kind::Star);
        assert_eq!(s.topology.as_ref().unwrap().schedule, None);
        apply(&mut s, "topology", Some("daisy_chain;U1/3, R4/1,R5/1"), mm).unwrap();
        let t = s.topology.clone().unwrap();
        assert_eq!(t.kind, Kind::DaisyChain);
        assert_eq!(t.schedule.unwrap(), ["U1/3", "R4/1", "R5/1"]);
        assert!(apply(&mut s, "topology", Some("ring"), mm).is_err());
        apply(&mut s, "topology", None, mm).unwrap();
        assert_eq!(s.topology, None);
    }

    /// ryueda 16.F: `parallel` takes entries by semicolons, and clears.
    #[test]
    fn parallel_applies() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "parallel", Some("0.2,10; 0.4,25,adjacent"), mm).unwrap();
        let p = s.parallel.clone().unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(
            (p[0].gap_nm, p[0].length_max_nm, p[0].layer_adjacent),
            (200_000, 10_000_000, false)
        );
        assert!(p[1].layer_adjacent);
        assert!(apply(&mut s, "parallel", Some("0.2"), mm).is_err());
        assert!(apply(&mut s, "parallel", Some("0.2,1,sideways"), mm).is_err());
        apply(&mut s, "parallel", None, mm).unwrap();
        assert_eq!(s.parallel, None);
    }

    /// ryueda 16.F: `stub_max` takes a length, and clears.
    #[test]
    fn stub_max_applies() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "stub_max", Some("1.5"), mm).unwrap();
        assert_eq!(s.stub_max_nm, Some(1_500_000));
        apply(&mut s, "stub_max", None, mm).unwrap();
        assert_eq!(s.stub_max_nm, None);
        apply(&mut s, "exposed_max", Some("20"), mm).unwrap();
        assert_eq!(s.exposed_max_nm, Some(20_000_000));
        apply(&mut s, "via_stub_max", Some("0.25"), mm).unwrap();
        assert_eq!(s.via_stub_max_nm, Some(250_000));
        apply(&mut s, "creepage", Some("6.4"), mm).unwrap();
        assert_eq!(s.creepage_nm, Some(6_400_000));
        apply(&mut s, "routing_priority", Some("3"), mm).unwrap();
        assert_eq!(s.routing_priority, Some(3));
        assert!(apply(&mut s, "routing_priority", Some("high"), mm).is_err());
    }

    /// ryueda 16.F: a match group is set whole from its JSON, only on the
    /// board, and removed.
    #[test]
    fn match_groups_apply() {
        let mut f = RulesFile::default();
        group(
            &mut f,
            None,
            "ddr_dq",
            Some(r#"{"nets":["dq*"],"pairs":["dqs_p"],"tolerance_ps":5}"#),
        )
        .unwrap();
        let g = &f.match_groups[&Id::parse("ddr_dq", "group").unwrap()];
        assert_eq!(
            (g.nets.len(), g.pairs.len(), g.tolerance_ps),
            (1, 1, Some(5))
        );
        assert!(group(&mut f, Some("fast"), "ddr_dq", None).is_err());
        assert!(group(&mut f, None, "ddr_dq", Some(r#"{"nets":1}"#)).is_err());
        group(&mut f, None, "ddr_dq", None).unwrap();
        assert!(f.match_groups.is_empty());
    }

    /// ryueda 16.F: a pair's neck and phase set and clear.
    #[test]
    fn pair_neck_and_phase_apply() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "pair.neck", Some("gap=0.1,length=2"), mm).unwrap();
        apply(&mut s, "pair.phase_max", Some("2ps"), mm).unwrap();
        let p = s.pair.unwrap();
        assert_eq!(
            p.neck,
            Some(crate::board::rules::PairNeck {
                gap_nm: 100_000,
                length_max_nm: 2_000_000
            })
        );
        assert_eq!(p.phase_max_ps, Some(2));
        assert!(apply(&mut s, "pair.neck", Some("gap=0.1"), mm).is_err());
        apply(&mut s, "pair.neck", None, mm).unwrap();
        apply(&mut s, "pair.phase_max", None, mm).unwrap();
        assert_eq!(s.pair, None);
    }

    /// ryueda 16.F: a class's delays take whole picoseconds, and clear.
    #[test]
    fn length_delays_apply() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "length.delay_max", Some("120ps"), mm).unwrap();
        apply(&mut s, "length.delay_match", Some("5"), mm).unwrap();
        let l = s.length.unwrap();
        assert_eq!((l.delay_max_ps, l.delay_match_ps), (Some(120), Some(5)));
        assert!(apply(&mut s, "length.delay_min", Some("1.5ns"), mm).is_err());
        apply(&mut s, "length.delay_max", None, mm).unwrap();
        apply(&mut s, "length.delay_match", None, mm).unwrap();
        assert_eq!(s.length, None);
        // ryueda 16.K, #2384.
        apply(&mut s, "length.vias_match", Some("true"), mm).unwrap();
        assert_eq!(s.length.unwrap().vias_match, Some(true));
        assert!(apply(&mut s, "length.vias_match", Some("3"), mm).is_err());
        apply(&mut s, "length.vias_match", None, mm).unwrap();
        assert_eq!(s.length, None);
    }

    /// ryueda 16.G: `testpoint` takes its fields by commas, refuses what
    /// it can't read, and clears; `testpoint_pads` takes a query.
    #[test]
    fn testpoint_keys_apply() {
        use super::super::file::PlacementSide;
        use super::super::rules::TestpointUnder;
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(
            &mut s,
            "testpoint",
            Some("size_min=0.8,spacing_min=2.54,to_part_min=1,to_edge=1,sides=bottom"),
            mm,
        )
        .unwrap_err();
        apply(
            &mut s,
            "testpoint",
            Some("size_min=0.8,spacing_min=2.54,to_part_min=1,to_edge_min=1,sides=both,under_part=forbid,grid=0.05"),
            mm,
        )
        .unwrap();
        let t = s.testpoint.clone().unwrap();
        assert_eq!(
            (
                t.size_min_nm,
                t.spacing_min_nm,
                t.to_part_min_nm,
                t.to_edge_min_nm,
                t.grid_nm
            ),
            (
                Some(800_000),
                Some(2_540_000),
                Some(1_000_000),
                Some(1_000_000),
                Some(50_000)
            )
        );
        assert_eq!(
            t.sides,
            Some(vec![PlacementSide::Top, PlacementSide::Bottom])
        );
        assert_eq!(t.under_part, Some(TestpointUnder::Forbid));
        for bad in ["", "sides=left", "under_part=maybe", "grid"] {
            assert!(apply(&mut s, "testpoint", Some(bad), mm).is_err(), "{bad}");
        }
        apply(&mut s, "testpoint", None, mm).unwrap();
        assert_eq!(s.testpoint, None);
        apply(&mut s, "testpoint_pads", Some(r#"{"kind": "via"}"#), mm).unwrap();
        assert_eq!(
            s.testpoint_pads,
            Some(crate::query::Query::Kind(crate::query::Kind::Via))
        );
        assert!(apply(&mut s, "testpoint_pads", Some("via"), mm).is_err());
        apply(&mut s, "testpoint_required", Some("each_end"), mm).unwrap();
        assert_eq!(
            s.testpoint_required,
            Some(super::super::rules::TestpointRequired::EachEnd)
        );
        assert!(apply(&mut s, "testpoint_required", Some("two"), mm).is_err());
        apply(&mut s, "testpoint_max", Some("2"), mm).unwrap();
        assert_eq!(s.testpoint_max, Some(2));
        assert!(apply(&mut s, "testpoint_max", Some("-1"), mm).is_err());
    }

    /// ryueda 16.F: `vias_max` takes a whole number, and clears.
    #[test]
    fn vias_max_applies() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(&mut s, "vias_max", Some("4"), mm).unwrap();
        assert_eq!(s.vias_max, Some(4));
        assert!(apply(&mut s, "vias_max", Some("-1"), mm).is_err());
        apply(&mut s, "vias_max", None, mm).unwrap();
        assert_eq!(s.vias_max, None);
    }

    /// ryueda 16.F: `via_styles` takes styles by semicolons, a span and
    /// a mask optional, and clears.
    #[test]
    fn via_styles_applies() {
        let mm = crate::units::Unit::Mm;
        let mut s = RuleSet::default();
        apply(
            &mut s,
            "via_styles",
            Some("std,0.3,0.6; micro,0.1,0.25,top-in1,filled"),
            mm,
        )
        .unwrap();
        let v = s.via_styles.as_ref().unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(
            (v[0].id.as_str(), v[0].drill_nm, v[0].diameter_nm),
            ("std", 300_000, 600_000)
        );
        assert_eq!(
            (v[1].from.as_deref(), v[1].to.as_deref()),
            (Some("top"), Some("in1"))
        );
        assert_eq!(v[1].mask, Some(rules::ViaMask::Filled));
        assert!(apply(&mut s, "via_styles", Some("std,0.3"), mm).is_err());
        assert!(apply(&mut s, "via_styles", Some("std,0.3,0.6,glossy"), mm).is_err());
        apply(&mut s, "via_styles", None, mm).unwrap();
        assert_eq!(s.via_styles, None);
    }
}
