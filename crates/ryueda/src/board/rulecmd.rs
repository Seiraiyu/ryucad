//! `board rules show | set | unset | explain` (design 924): a board's
//! `rules.json` written by key, and its resolved rules read back.

use super::cmd::{board_of, find};
use super::rules::{
    self, FanoutDirection, FanoutPads, FanoutRule, LayerPair, LayerRule, LengthRule, PairRule,
    PiRule, PourRule, RuleSet, RulesFile, TuneRule, ViaRule,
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
pub const KEYS: [&str; 34] = [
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
    "length.min",
    "length.max",
    "length.match",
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
];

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
            let x = v.map(len).transpose()?;
            match &k[7..] {
                "min" => r.min_nm = x,
                "max" => r.max_nm = x,
                "match" => r.match_nm = x,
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
        (k, _) => return Err(unknown(k)),
    }
    Ok(())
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
pub fn show(p: &Project, board: &str) -> Result<Value> {
    let b = find(p, board)?;
    let r = rules::of(p, b)?;
    let file = match &b.rules {
        None => Value::Null,
        Some(l) => {
            serde_json::to_value(l.item.as_ref().map_err(Clone::clone)?).expect("serialises")
        }
    };
    Ok(
        json!({"board": format!("board/{}", b.id), "revision": b.revision, "path": path(&b.id), "file": file, "rules": r.to_json()}),
    )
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
    {
        let s = set_of(&mut f, class)?;
        for kv in pairs {
            if unset {
                apply(s, kv, None, unit)?;
            } else {
                let (k, v) = kv
                    .split_once('=')
                    .ok_or_else(|| invalid(format!("{kv} isn't key=value"), "set"))?;
                apply(s, k, Some(v), unit)?;
            }
        }
    }
    f.classes.retain(|_, s| !s.is_empty());
    let before = super::drc::now(session, &id);
    write(session, &id, &f, &format!("board {id} rules"))?;
    let mut v = show(session.project(), id.as_str())?;
    v["drc"] = super::drc::delta(session, &id, before);
    Ok(v)
}

/// The nets a reference's copper claims: a pad's, a track's, a via's, or
/// `net:<name>`'s own.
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
        refs.iter()
            .map(|r| super::route::net_ref(p, &design, id.as_str(), r))
            .collect::<Result<_>>()?
    };
    let shapes = session.board_shapes(&id)?;
    let p = session.project();
    let r = rules::of(p, &p.boards[&id])?;
    let mut items = Vec::new();
    let mut nets = Vec::new();
    for x in &refs {
        let (full, net) = nets_of(&shapes, id.as_str(), x).ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("board {id} has no pad, track, via or net {x}"),
            )
            .with("ref", x)
        })?;
        let class = net.as_ref().and_then(|n| r.class_of.get(n)).cloned();
        let mut item = json!({
            "reference": full,
            "net": net,
            "class": class,
            "clearance_nm": r.clearance(net.as_deref()),
            "track_width_nm": r.track_width_min(net.as_deref()),
            "edge_clearance_nm": r.edge_clearance(net.as_deref()),
            "hole_clearance_nm": r.hole_clearance(net.as_deref()),
        });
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
                        json!({"pair": {"with": q, "polarity": pol}, "width_nm": pr.width,
                               "gap_nm": pr.gap, "via_pitch_nm": pr.via_pitch,
                               "uncoupled_max_nm": pr.uncoupled_max, "skew_max_nm": pr.skew_max})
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
    }
    let mut v = json!({"board": format!("board/{id}"), "preset": r.preset.name, "items": items});
    if let [a, b] = nets.as_slice() {
        fn side(n: &Option<String>) -> Vec<&str> {
            n.iter().map(String::as_str).collect()
        }
        v["pair"] = json!({"clearance_nm": r.pair_clearance(&side(a), &side(b))});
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
    crate::import::carried::mark_with(&carried, &mut list);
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
        show(session.project(), id.as_str())?
    } else {
        let before = super::drc::now(session, &id);
        write(
            session,
            &id,
            &f,
            &format!("board {id} waivers from import {iid}"),
        )?;
        let mut v = show(session.project(), id.as_str())?;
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
    let before = super::drc::now(session, &id);
    write(session, &id, &f, &format!("board {id} waiver"))?;
    let mut v = show(session.project(), id.as_str())?;
    v["drc"] = super::drc::delta(session, &id, before);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
