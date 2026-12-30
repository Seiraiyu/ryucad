//! `board length` (ryueda 8.C): each net's routed length, per layer and
//! through vias, its pad-to-pad paths, its class's length rule with its
//! source, and how far it is from the rule.

use serde_json::{Value, json};

use super::length::of_net;
use crate::error::{Code, Error, Result};
use crate::session::Session;

/// The most pad pairs listed for one net; the rest are counted.
const MAX_PAIRS: usize = 256;

pub fn length(
    session: &mut Session,
    board: &str,
    net: Option<&str>,
    class: Option<&str>,
) -> Result<Value> {
    let id = super::cmd::find(session.project(), board)?.id.clone();
    let check = session.board_check(&id)?;
    let p = session.project();
    let file = super::cmd::board_of(&p.boards[&id])?;
    let stackup = super::stackup::on(&p.presets, &p.boards[&id], file);
    let rules = &check.rules;
    let nets: Vec<String> = match (net, class) {
        (Some(n), _) => vec![super::route::net_of(
            &*super::route::nets(p, &file.design)?,
            &file.design,
            n,
        )?],
        (None, Some(c)) => {
            let c = crate::id::Id::parse(c, "class")?;
            let v: Vec<String> = rules
                .class_of
                .iter()
                .filter(|(_, x)| **x == c)
                .map(|(n, _)| n.clone())
                .collect();
            if v.is_empty() {
                return Err(Error::new(
                    Code::BoardClassNotFound,
                    format!("no net of board {id} is in class {c}"),
                )
                .with("class", c.as_str()));
            }
            v
        }
        (None, None) => {
            let mut v: Vec<String> = check.shapes.tracks.iter().map(|t| t.net.clone()).collect();
            v.sort();
            v.dedup();
            v
        }
    };
    let lengths: Vec<super::length::NetLength> = nets
        .iter()
        .map(|n| of_net(&check.shapes, &stackup, n))
        .collect();
    let longest = lengths.iter().filter_map(|l| l.length_nm).max();
    let mut out = Vec::new();
    for l in &lengths {
        let n = &l.net;
        let mut v = json!({
            "net": n,
            "length_nm": l.length_nm,
            "through_pour": l.through_pour,
            "per_layer_nm": l.per_layer,
            "vias_nm": l.vias_nm,
            "pairs": l.pairs.iter().take(MAX_PAIRS)
                .map(|(a, b, d)| json!({"a": a, "b": b, "length_nm": d}))
                .collect::<Vec<_>>(),
        });
        if l.pairs.len() > MAX_PAIRS {
            v["pairs_listed"] = json!(MAX_PAIRS);
            v["pairs_total"] = json!(l.pairs.len());
        }
        if let Some((c, r)) = rules.length_of(n) {
            let src = format!("class:{c}");
            let mut rule = serde_json::Map::new();
            for (k, x) in [
                ("min_nm", r.min_nm),
                ("max_nm", r.max_nm),
                ("match_nm", r.match_nm),
            ] {
                if let Some(x) = x {
                    rule.insert(k.into(), json!({"value": x, "source": src}));
                }
            }
            v["rule"] = Value::Object(rule);
            if let Some(len) = l.length_nm {
                // How far past its bounds: over max, under min, or short of
                // the class's longest by more than the match (when this
                // answer holds the class).
                let mut off = r.max_nm.map_or(0, |m| (len - m).max(0))
                    + r.min_nm.map_or(0, |m| (m - len).max(0));
                if class.is_some()
                    && let (Some(m), Some(top)) = (r.match_nm, longest)
                {
                    off += (top - m - len).max(0);
                }
                v["off_nm"] = json!(off);
            }
        }
        if let Some((q, _)) = rules.pair_of.get(n) {
            v["pair"] = json!({"with": q, "skew_max_nm": rules.pair_on(n, 0).skew_max,
                               "reached_nm": l.reached_nm});
        }
        out.push(v);
    }
    let mut v = json!({"board": format!("board/{id}"), "nets": out});
    if class.is_some() {
        v["longest_nm"] = json!(longest);
    }
    Ok(v)
}
