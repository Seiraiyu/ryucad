//! `board impedance` (ryueda 8.C): a net's target, each layer's line and
//! solved width and gap with their sources, the impedance of every routed
//! segment, and its findings; or, with `--calc`, the line alone.

use ryu_board::impedance as z;
use serde_json::{Value, json};

use super::rules::Solved;
use crate::error::{Code, Error, Result};
use crate::session::Session;

fn line_json(g: &z::Geometry) -> Value {
    match *g {
        z::Geometry::Microstrip { h, t, er } => {
            json!({"h_nm": h as i64, "t_nm": t as i64, "er": er})
        }
        z::Geometry::CoatedMicrostrip { h, t, er, mask } => {
            json!({"h_nm": h as i64, "t_nm": t as i64, "er": er, "mask": {"thickness_nm": mask.c as i64, "er": mask.er}})
        }
        z::Geometry::Stripline { h1, h2, t, er } => {
            json!({"h1_nm": h1 as i64, "h2_nm": h2 as i64, "t_nm": t as i64, "er": er})
        }
    }
}

fn model_json(m: z::Model, mut v: Value) -> Value {
    v["model"] = json!(m.name());
    v["citation"] = json!(m.citation());
    v["range"] = json!(m.range());
    v["accuracy"] = json!(m.accuracy());
    v
}

const NOTE: &str = "static and lossless; an outer layer is under the preset's solder mask when it gives one (a plane over the dielectric), else bare";

fn invalid(msg: &str, param: &str) -> Error {
    Error::new(Code::InvalidParam, msg.to_owned()).with("param", param)
}

/// `board.impedance`: `ask` is `{net?, layer?, calc?, width?, gap?}`.
pub fn impedance(session: &mut Session, board: &str, ask: &Value) -> Result<Value> {
    let id = super::cmd::find(session.project(), board)?.id.clone();
    let check = session.board_check(&id)?;
    let mask = check.rules.preset.solder_mask;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let file = super::cmd::board_of(&p.boards[&id])?;
    let stackup = super::stackup::of(file);
    let n = super::stackup::copper_count(file);
    let field = |k: &str| super::route::field(ask, k).filter(|v| !v.is_null());
    let layer_of = |v: &Value| -> Result<usize> {
        let t = v
            .as_str()
            .ok_or_else(|| invalid("--layer is top, in1 … or bottom", "layer"))?;
        Ok(super::route::named_layer(t, n, "layer")?
            .index(n)
            .expect("a named layer"))
    };
    let geometry = |l: usize| -> Result<z::Geometry> {
        super::stackup::line(&stackup, l, mask).map_err(|e| {
            Error::new(
                Code::ImpedanceNoData,
                format!(
                    "stackup entry {} has no εr: no line can be computed over it",
                    e.entry
                ),
            )
            .with("entry", e.entry)
            .with("pointer", format!("/stackup/layers/{}", e.entry))
        })
    };
    if field("calc").and_then(Value::as_bool) == Some(true) {
        let l = layer_of(field("layer").ok_or_else(|| invalid("--calc needs --layer", "layer"))?)?;
        let w = super::route::positive(
            field("width").ok_or_else(|| invalid("--calc needs --width", "width"))?,
            unit,
            "width",
        )?;
        let g = geometry(l)?;
        let (m, ohms) = g.single(w as f64);
        let mut v = json!({
            "board": format!("board/{id}"),
            "layer": super::file::CopperLayer::at(l, n).short(),
            "inputs": line_json(&g),
            "width_nm": w,
            "single": model_json(m, json!({"impedance_mohm": z::mohm(ohms), "in_range": g.in_range(w as f64, None)})),
            "note": NOTE,
        });
        if let Some(gv) = field("gap") {
            let s = super::route::positive(gv, unit, "gap")?;
            let (dm, d) = g.diff(w as f64, s as f64);
            v["pair"] = model_json(
                dm,
                json!({"gap_nm": s, "diff_mohm": z::mohm(d), "in_range": g.in_range(w as f64, Some(s as f64))}),
            );
        }
        return Ok(v);
    }
    let net_text = field("net")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("give --net, or --calc", "net"))?;
    let net = super::route::net_of(
        &super::route::nets(p, &file.design)?,
        &file.design,
        net_text,
    )?;
    let rules = &check.rules;
    let only = field("layer").map(layer_of).transpose()?;
    let partner: Vec<&super::shapes::TrackInfo> = match rules.pair_of.get(&net) {
        Some((q, _)) => check.shapes.tracks.iter().filter(|t| &t.net == q).collect(),
        None => Vec::new(),
    };
    let mut layers = Vec::new();
    for l in (0..n).filter(|l| only.is_none_or(|o| o == *l)) {
        let lname = super::file::CopperLayer::at(l, n).short();
        let mut row = json!({"layer": lname});
        match super::stackup::line(&stackup, l, mask) {
            Ok(g) => {
                row["inputs"] = line_json(&g);
                if let Some(x) = rules.solved.get(&(net.clone(), l)) {
                    row["solved"] = match x {
                        Solved::Single { width, model } => {
                            json!({"width_nm": width, "source": format!("impedance:{model}")})
                        }
                        Solved::Pair { width, gap, .. } => {
                            json!({"width_nm": width, "gap_nm": gap})
                        }
                        Solved::Unreachable {
                            closest_mohm,
                            at_nm,
                            model,
                        } => {
                            json!({"unreachable": {"closest_mohm": closest_mohm, "at_nm": at_nm, "model": model}})
                        }
                        Solved::NoData { entry } => json!({"no_data": {"entry": entry}}),
                    };
                }
                if rules.pair_of.contains_key(&net) {
                    let pr = rules.pair_on(&net, l);
                    row["width_nm"] = json!(pr.width);
                    row["gap_nm"] = json!(pr.gap);
                } else {
                    row["width_nm"] = json!(rules.track_width_on(Some(&net), l));
                }
                let tracks: Vec<Value> = check
                    .shapes
                    .tracks
                    .iter()
                    .filter(|t| t.net == net && t.layer.index(n) == Some(l))
                    .map(|t| {
                        let segs: Vec<Value> =
                            super::controlled::segments(rules, &g, &net, t, &partner, n)
                                .into_iter()
                                .map(|(k, j)| match j {
                                    Some((m, mohm, ok)) => json!({"segment": k, "model": m.name(), "impedance_mohm": mohm, "in_range": ok}),
                                    None => json!({"segment": k, "coupled": false}),
                                })
                                .collect();
                        json!({"reference": format!("{id}:track/{}", t.id), "width_nm": t.width_nm, "segments": segs})
                    })
                    .collect();
                row["tracks"] = json!(tracks);
            }
            Err(e) => {
                row["no_data"] =
                    json!({"entry": e.entry, "pointer": format!("/stackup/layers/{}", e.entry)})
            }
        }
        layers.push(row);
    }
    let findings: Vec<&super::drc::Finding> = check
        .findings
        .iter()
        .filter(|f| {
            matches!(
                f.code,
                Code::DrcImpedance
                    | Code::DrcReferenceVoid
                    | Code::ImpedanceNoData
                    | Code::ImpedanceOutOfRange
                    | Code::ImpedanceUnreachable
            )
        })
        .filter(|f| f.details["net"] == net.as_str())
        .collect();
    Ok(json!({
        "board": format!("board/{id}"),
        "net": net,
        "target_mohm": rules.target_of.get(&net),
        "pair": rules.pair_of.get(&net).map(|(q, pol)| json!({"with": q, "polarity": pol})),
        "tolerance_ppm": rules.impedance_tolerance(Some(&net)),
        "layers": layers,
        "findings": findings,
        "note": NOTE,
    }))
}
