//! Rekeys (ryueda 15.B, design 1366 phase 6): a net's or a rail's ID
//! changed everywhere it is named, as one write. Merge's `clash::follow`
//! (#860) renames most references; [`more`] adds the layout's part keys
//! and bus entries, the style's overrides, boards' channels and waivers,
//! and the records the checks key by finding. The object's own file
//! moves.

use crate::clash::{Renamed, follow};
use crate::session::Session;
use crate::validate::json_of;
use crate::write::Writes;
use ryu_session::fresh::Files;
use serde_json::{Value, json};

/// The project's files as the request sees them: the disk, with what the
/// request (or a batch's earlier ops) has staged over it.
pub(crate) fn files(session: &Session) -> Files {
    let mut f: Files = (*session.files()).clone();
    for (p, b) in session.dry_writes() {
        match b {
            Some(b) => {
                f.insert(p.clone(), b.clone());
            }
            None => {
                f.remove(p);
            }
        }
    }
    f
}

/// Renames `what` everywhere, as one commit: the files that name it, its
/// own file moved, and `erc.json`'s waivers of its findings. Answers the
/// paths touched, in order.
pub(crate) fn commit(
    session: &mut Session,
    label: &str,
    what: &Renamed,
) -> crate::error::Result<Vec<String>> {
    let f = files(session);
    let mut w = writes_over(&f, what);
    erc_waivers(session, what, &f, &mut w)?;
    let touched: Vec<String> = w.paths().iter().map(|p| (*p).to_owned()).collect();
    crate::write::commit(session, label, w)?;
    Ok(touched)
}

/// The writes that move every user of rail `rail` onto the net `target`
/// (`<block>/<net>`), the rail's file deleted, and the layout's power
/// ports dropped (named in the second value). Refused when a pin or port
/// on the rail is in another block, or when a board's design holds the
/// block other than once.
pub(crate) fn onto_net(
    session: &Session,
    rail: &crate::id::Id,
    target: &str,
) -> crate::error::Result<(Writes, Vec<String>)> {
    use crate::error::{Code, Error};
    let p = session.project();
    let (b, net, _) = crate::partcmd::net(p, target)?;
    let block = b.id.to_string();
    let using = crate::write::users(p, &crate::conn::Node::Rail(rail.clone()), None);
    let others: std::collections::BTreeSet<&str> = using
        .iter()
        .filter(|u| !u.starts_with("board/"))
        .filter_map(|u| u.split('/').next())
        .filter(|ub| *ub != block)
        .collect();
    if !others.is_empty() {
        let list: Vec<&str> = others.iter().copied().collect();
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "rail {rail} is used in {} as well as {block}: reassign it to a rail, or move those first",
                list.join(", ")
            ),
        )
        .with("param", "reassign")
        .with("blocks", &list));
    }
    let f = files(session);
    let mut w = Writes::default();
    let mut dropped = Vec::new();
    let key = format!("rail:{rail}");
    for (path, bytes) in &f {
        let Some(mut v) = json_of(bytes) else {
            continue;
        };
        let seg: Vec<&str> = path.trim_end_matches(".json").split('/').collect();
        let mut hit = false;
        match seg.as_slice() {
            ["blocks", bb, "components" | "instances", _] if *bb == block => {
                for k in ["pins", "ports"] {
                    for x in v
                        .get_mut(k)
                        .and_then(Value::as_object_mut)
                        .into_iter()
                        .flat_map(|m| m.values_mut())
                    {
                        if x.get("rail").and_then(Value::as_str) == Some(rail.as_str()) {
                            *x = json!(net.to_string());
                            hit = true;
                        }
                    }
                }
            }
            ["blocks", bb, "layout"] if *bb == block => {
                let mut gone = false;
                for k in ["placed", "text"] {
                    if let Some(m) = v.get_mut(k).and_then(Value::as_object_mut)
                        && m.remove(&key).is_some()
                    {
                        gone = true;
                    }
                }
                if let Some(m) = v.get_mut("labels").and_then(Value::as_object_mut)
                    && let Some(x) = m.remove(&key)
                {
                    m.insert(net.to_string(), x);
                    hit = true;
                }
                if gone {
                    dropped.push(format!("{block}/{key}"));
                }
                hit |= gone;
            }
            ["boards", board, "tracks" | "vias" | "pours" | "channels", _]
                if v.get("net").and_then(Value::as_str) == Some(key.as_str()) =>
            {
                v["net"] = json!(local_of_block(&f, board, &block, net.as_str())?);
                hit = true;
            }
            _ => {}
        }
        if hit {
            w.0.push((path.clone(), Some(crate::canonical::to_string(&v))));
        }
    }
    w.delete(crate::topcmd::rail_path(rail));
    Ok((w, dropped))
}

/// The local ref of net `net` of `block` on board `board`: `net` when the
/// block is the board's design's root, `<path>/<net>` at its one
/// occurrence; refused when it occurs other than once.
fn local_of_block(
    files: &Files,
    board: &str,
    block: &str,
    net: &str,
) -> crate::error::Result<String> {
    use crate::error::{Code, Error};
    let read = |p: String, k: &str| {
        files
            .get(&p)
            .and_then(|b| json_of(b))
            .and_then(|v| v[k].as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let design = read(format!("boards/{board}/board.json"), "design");
    let root = read(format!("designs/{design}.json"), "root");
    let mut found = Vec::new();
    let mut stack = vec![(root, String::new())];
    while let Some((at, path)) = stack.pop() {
        if at == block {
            found.push(path.clone());
        }
        let prefix = format!("blocks/{at}/instances/");
        for (p, b) in files.range(prefix.clone()..) {
            let Some(rest) = p.strip_prefix(&prefix) else {
                break;
            };
            let Some(iid) = rest.strip_suffix(".json") else {
                continue;
            };
            if let Some(of) = json_of(b).and_then(|v| v["of"].as_str().map(str::to_owned)) {
                let at = match path.as_str() {
                    "" => iid.to_owned(),
                    p => format!("{p}/{iid}"),
                };
                stack.push((of, at));
            }
        }
    }
    match found.as_slice() {
        [one] if one.is_empty() => Ok(net.to_owned()),
        [one] => Ok(format!("{one}/{net}")),
        _ => Err(Error::new(
            Code::InvalidParam,
            format!(
                "board {board}'s design holds block {block} {} times: its copper on the rail can't go to one net; reassign to a rail",
                found.len()
            ),
        )
        .with("param", "reassign")),
    }
}

/// The object's own file under its ID `id`.
fn own(what: &Renamed, id: &str) -> String {
    match what {
        Renamed::Net { block, .. } => format!("blocks/{block}/nets/{id}.json"),
        Renamed::Rail { .. } => format!("rails/{id}.json"),
        Renamed::Component { block, .. } => format!("blocks/{block}/components/{id}.json"),
    }
}

/// The writes that rename `what` in `files`: each file that names it,
/// canonical, and the object's own file moved (the old path deleted).
pub(crate) fn writes_over(files: &Files, what: &Renamed) -> Writes {
    let mut w = Writes::default();
    let (old, to) = match what {
        Renamed::Net { old, to, .. }
        | Renamed::Rail { old, to }
        | Renamed::Component { old, to, .. } => (old, to),
    };
    let (from, into) = (own(what, old), own(what, to));
    for (p, b) in files {
        let Some(mut v) = json_of(b) else { continue };
        let mut hit = follow(&mut v, p, what, files);
        hit |= more(&mut v, p, what, files);
        if *p == from {
            w.delete(p.clone());
            w.0.push((into.clone(), Some(crate::canonical::to_string(&v))));
        } else if hit {
            w.0.push((p.clone(), Some(crate::canonical::to_string(&v))));
        }
    }
    w
}

/// Renames `old` to `to` among the keys of the object `v[k]`.
fn rekey_map(v: &mut Value, k: &str, old: &str, to: &str) -> bool {
    let Some(m) = v.get_mut(k).and_then(Value::as_object_mut) else {
        return false;
    };
    match m.remove(old) {
        Some(x) => {
            m.insert(to.to_owned(), x);
            true
        }
        None => false,
    }
}

/// Each string equal to `old` in the array `v[k]`, made `to`.
fn swap_list(v: &mut Value, k: &str, old: &str, to: &str) -> bool {
    let mut hit = false;
    for s in v
        .get_mut(k)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if s.as_str() == Some(old) {
            *s = json!(to);
            hit = true;
        }
    }
    hit
}

/// `v[k]`, when it is the string `old`, made `to`.
fn swap_field(v: &mut Value, k: &str, old: &str, to: &str) -> bool {
    if v.get(k).and_then(Value::as_str) == Some(old) {
        v[k] = json!(to);
        return true;
    }
    false
}

/// What [`follow`] leaves: a rail's part keys in every layout
/// (`rail:<id>`: placed, text, before, labels, routes, regions' and
/// instructions' parts); nets' and rails' bus entries and instructions'
/// `net`; the style's overrides and rules.
pub(crate) fn more(v: &mut Value, path: &str, what: &Renamed, files: &Files) -> bool {
    let seg: Vec<&str> = path.trim_end_matches(".json").split('/').collect();
    let (key_old, key_to, layout_block) = match what {
        Renamed::Rail { old, to } => (format!("rail:{old}"), format!("rail:{to}"), None),
        Renamed::Net { block, old, to } => (old.clone(), to.clone(), Some(block.as_str())),
        Renamed::Component { .. } => return false,
    };
    let rail = matches!(what, Renamed::Rail { .. });
    let mut hit = false;
    match seg.as_slice() {
        ["blocks", b, "layout"] if layout_block.is_none_or(|lb| lb == *b) => {
            if rail {
                for k in ["placed", "text", "labels", "routes"] {
                    hit |= rekey_map(v, k, &key_old, &key_to);
                }
                if let Some(m) = v.get_mut("before").and_then(Value::as_object_mut) {
                    for x in m.values_mut() {
                        if let Some(o) = x.as_object_mut()
                            && let Some(y) = o.remove(&key_old)
                        {
                            o.insert(key_to.clone(), y);
                            hit = true;
                        }
                    }
                }
                if let Some(m) = v.get_mut("regions").and_then(Value::as_object_mut) {
                    for r in m.values_mut() {
                        hit |= swap_list(r, "parts", &key_old, &key_to);
                    }
                }
            }
            if let Some(m) = v.get_mut("buses").and_then(Value::as_object_mut) {
                for bus in m.values_mut() {
                    for e in bus
                        .get_mut("entries")
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                    {
                        hit |= swap_field(e, "net", &key_old, &key_to);
                    }
                }
            }
            // Each instruction is `{"op": …, …}` (ryusch::layout::Instruction).
            for i in v
                .get_mut("instructions")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                hit |= swap_field(i, "net", &key_old, &key_to);
                if rail {
                    hit |= swap_list(i, "parts", &key_old, &key_to);
                    for k in ["of", "to"] {
                        hit |= swap_field(i, k, &key_old, &key_to);
                    }
                }
            }
        }
        ["style"] => {
            let (o, t) = match what {
                Renamed::Rail { old, to } => (format!("rail/{old}"), format!("rail/{to}")),
                Renamed::Net { block, old, to } => {
                    (format!("net/{block}/{old}"), format!("net/{block}/{to}"))
                }
                Renamed::Component { .. } => unreachable!("returned above"),
            };
            hit |= rekey_map(v, "overrides", &o, &t);
            if let Renamed::Rail { old, to } = what {
                for r in v
                    .get_mut("rules")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    if let Some(s) = r.get_mut("select") {
                        hit |= swap_field(s, "rail", old, to);
                    }
                }
            }
        }
        ["boards", _, "channels", _] => {
            for k in ["net", "pair"] {
                if let Some(t) = v.get(k).and_then(Value::as_str).map(str::to_owned)
                    && let Some(m) = local(files, &t, what)
                {
                    v[k] = json!(m);
                    hit = true;
                }
            }
        }
        ["boards", board, "rules"] => hit |= waivers(v, board, what, files),
        ["sims", _] => {
            let mut fix = |x: &mut Value| {
                if let Some(t) = x.as_str().map(str::to_owned)
                    && let Some(m) = local(files, &t, what)
                {
                    *x = json!(m);
                    hit = true;
                }
            };
            if let Some(g) = v.get_mut("ground") {
                fix(g);
            }
            for k in ["sources", "loads"] {
                for x in v
                    .get_mut(k)
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    if let Some(at) = x.get_mut("at").and_then(Value::as_array_mut)
                        && at.len() > 2
                    {
                        fix(&mut at[2]);
                    }
                }
            }
            for x in v
                .get_mut("probes")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(n) = x.get_mut("net") {
                    fix(n);
                }
            }
        }
        // `suggest.params` is a request's params as asked then, left alone:
        // applying it goes through the request's own checks.
        ["comments", _] => {
            for pin in v
                .get_mut("pins")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let Some(r) = pin.get("ref").and_then(Value::as_str).map(str::to_owned) else {
                    continue;
                };
                if let Some(m) = comment_ref(files, &r, what) {
                    pin["ref"] = json!(m);
                    hit = true;
                }
            }
        }
        ["review", _] => hit |= review(v, what, files),
        _ => {}
    }
    hit
}

/// A comment's pinned ref (`<block>/<net>`, `<block>/rail:<id>` or
/// `<board>:net:<local ref>`) renamed with `what`, when it names it.
fn comment_ref(files: &Files, r: &str, what: &Renamed) -> Option<String> {
    match what {
        Renamed::Net { block, old, to } if r == format!("{block}/{old}") => {
            return Some(format!("{block}/{to}"));
        }
        Renamed::Rail { old, to } => {
            if let Some(b) = r.strip_suffix(&format!("/rail:{old}")) {
                return Some(format!("{b}/rail:{to}"));
            }
        }
        _ => {}
    }
    let (b, n) = r.split_once(":net:")?;
    local(files, n, what).map(|m| format!("{b}:net:{m}"))
}

/// A review record's flattened refs (`<design>:<local>`) renamed with
/// `what` (`follow` moved its `<block>/<net>` ones), and every finding
/// keyed again as the checks key it (`erc::finding_id` over its code, the
/// record's design and its refs), so it still matches its finding.
fn review(v: &mut Value, what: &Renamed, files: &Files) -> bool {
    let design = v
        .get("design")
        .and_then(Value::as_str)
        .and_then(|d| crate::id::Id::parse(d, "design").ok());
    let Some(m) = v.get_mut("findings").and_then(Value::as_object_mut) else {
        return false;
    };
    let mut hit = false;
    let all: Vec<(String, Value)> = std::mem::take(m).into_iter().collect();
    for (k, mut f) in all {
        let mut moved = false;
        for r in f
            .get_mut("refs")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(s) = r.as_str().map(str::to_owned)
                && s.contains(':')
                && let Some(n) = local(files, &s, what)
            {
                *r = json!(n);
                moved = true;
            }
        }
        let key = match (
            moved,
            serde_json::from_value::<crate::error::Code>(f["code"].clone()),
            &design,
        ) {
            (true, Ok(code), Some(d)) => {
                let refs: Vec<String> = f["refs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r.as_str().map(str::to_owned))
                    .collect();
                crate::erc::finding_id(code, d, &refs)
            }
            _ => k,
        };
        hit |= moved;
        m.insert(key, f);
    }
    hit
}

/// `erc.json`'s waivers moved with `what` (Q2065): each waived finding
/// before the write whose refs name the old key, keyed by the ID its
/// renamed refs give. The waiver keeps only its reason and author, so the
/// findings now are what say which refs it covered; a waiver whose
/// finding isn't found (already stale) stays as it is.
pub(crate) fn erc_waivers(
    session: &Session,
    what: &Renamed,
    files: &Files,
    w: &mut Writes,
) -> crate::error::Result<()> {
    let path = crate::project::ERC;
    let Some(mut v) = files.get(path).and_then(|b| json_of(b)) else {
        return Ok(());
    };
    let Some(ws) = v.get_mut("waivers").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    if ws.is_empty() {
        return Ok(());
    }
    let mut moved = false;
    for f in crate::erc::findings_now(session.project()) {
        let Some(x) = ws.remove(&f.id) else { continue };
        let refs: Vec<String> = f
            .refs
            .iter()
            .map(|r| local(files, r, what).unwrap_or_else(|| r.clone()))
            .collect();
        let id = crate::erc::finding_id(f.code, &f.design, &refs);
        moved |= id != f.id;
        ws.insert(id, x);
    }
    if moved {
        w.0.retain(|(p, _)| p != path);
        w.0.push((path.to_owned(), Some(crate::canonical::to_string(&v))));
    }
    Ok(())
}

/// `text` (a board's net reference as typed: a local ref, perhaps after
/// `<design>:`) with the renamed object's ID in it replaced, when it is
/// in the ID form and names `what` (instance paths checked against the
/// block, as `follow` checks tracks'); `None` otherwise, a name included:
/// it still resolves.
fn local(files: &Files, text: &str, what: &Renamed) -> Option<String> {
    let (design, rest) = match text.split_once(':') {
        Some((d, r)) if d != "rail" => (Some(d), r),
        _ => (None, text),
    };
    let moved = match what {
        Renamed::Rail { old, to } => (rest == format!("rail:{old}")).then(|| format!("rail:{to}")),
        Renamed::Net { block, old, to } => {
            let (head, last) = rest.rsplit_once('/').unwrap_or(("", rest));
            (last == old && crate::clash::occurrence_blocks(files, rest).contains(block)).then(
                || match head {
                    "" => to.clone(),
                    h => format!("{h}/{to}"),
                },
            )
        }
        Renamed::Component { .. } => None,
    }?;
    Some(match design {
        Some(d) => format!("{d}:{moved}"),
        None => moved,
    })
}

/// A board's waivers whose refs name `what` (`<board>:net:<local ref>`):
/// the refs renamed, and each waiver keyed again by its finding's ID, so
/// it still matches its finding.
fn waivers(v: &mut Value, board: &str, what: &Renamed, files: &Files) -> bool {
    let Some(ws) = v.get_mut("waivers").and_then(Value::as_object_mut) else {
        return false;
    };
    let prefix = format!("{board}:net:");
    let mut moved = Vec::new();
    for (id, w) in ws.iter_mut() {
        let mut changed = false;
        for r in w
            .get_mut("refs")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(net) = r.as_str().and_then(|s| s.strip_prefix(&prefix))
                && let Some(m) = local(files, net, what)
            {
                *r = json!(format!("{prefix}{m}"));
                changed = true;
            }
        }
        if changed {
            moved.push(id.clone());
        }
    }
    let hit = !moved.is_empty();
    for id in moved {
        let w = ws.remove(&id).expect("listed above");
        let Ok(code) = serde_json::from_value::<crate::error::Code>(w["code"].clone()) else {
            // Not a waiver the board reads: left under its key.
            ws.insert(id, w);
            continue;
        };
        let refs: Vec<String> = w["refs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str().map(str::to_owned))
            .collect();
        ws.insert(crate::board::drc::finding_id(code, board, &refs), w);
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn files(list: &[(&str, Value)]) -> Files {
        list.iter()
            .map(|(p, v)| {
                (
                    (*p).to_owned(),
                    crate::canonical::to_string(v).into_bytes().into(),
                )
            })
            .collect()
    }

    fn written(w: &Writes) -> BTreeMap<String, Value> {
        w.0.iter()
            .filter_map(|(p, t)| Some((p.clone(), serde_json::from_str(t.as_deref()?).unwrap())))
            .collect()
    }

    #[test]
    fn a_rails_layout_keys_and_style_overrides_follow_it() {
        let f = files(&[
            (
                "blocks/b/layout.json",
                json!({
                    "placed": {"rail:gnd": {"at": [0, 0]}, "r1": {"at": [1, 1]}},
                    "labels": {"rail:gnd": [{"at": [2, 2]}]},
                    "regions": {"x": {"parts": ["rail:gnd", "r1"]}},
                    "instructions": [{"op": "group", "parts": ["rail:gnd"]}]
                }),
            ),
            (
                "style.json",
                json!({"overrides": {"rail/gnd": {"colour": "#000"}, "net/b/sda": {}},
                       "rules": [{"select": {"rail": "gnd"}, "colour": "#111"}]}),
            ),
        ]);
        let what = Renamed::Rail {
            old: "gnd".into(),
            to: "vss".into(),
        };
        let got = written(&writes_over(&f, &what));
        let l = &got["blocks/b/layout.json"];
        assert!(
            l["placed"].get("rail:vss").is_some() && l["placed"].get("rail:gnd").is_none(),
            "{l}"
        );
        assert!(l["labels"].get("rail:vss").is_some(), "{l}");
        assert_eq!(l["regions"]["x"]["parts"], json!(["rail:vss", "r1"]));
        assert_eq!(l["instructions"][0]["parts"], json!(["rail:vss"]));
        let s = &got["style.json"];
        assert!(s["overrides"].get("rail/vss").is_some(), "{s}");
        assert_eq!(s["rules"][0]["select"]["rail"], "vss");
    }

    #[test]
    fn a_boards_channels_and_waivers_follow_a_rail() {
        let f = files(&[
            ("boards/m/board.json", json!({"design": "main"})),
            (
                "boards/m/channels/c1.json",
                json!({"net": "rail:gnd", "pair": null}),
            ),
            ("boards/m/channels/c2.json", json!({"net": "main:rail:gnd"})),
            ("boards/m/channels/c3.json", json!({"net": "GND"})),
            (
                "boards/m/vias/v1.json",
                json!({"net": "rail:gnd", "at": [0, 0]}),
            ),
        ]);
        let w = writes_over(
            &f,
            &Renamed::Rail {
                old: "gnd".into(),
                to: "vss".into(),
            },
        );
        let get = |p: &str| {
            w.0.iter()
                .find(|(q, _)| q == p)
                .and_then(|(_, t)| t.clone())
        };
        assert!(
            get("boards/m/channels/c1.json")
                .unwrap()
                .contains("\"rail:vss\"")
        );
        assert!(
            get("boards/m/channels/c2.json")
                .unwrap()
                .contains("\"main:rail:vss\"")
        );
        assert!(
            get("boards/m/channels/c3.json").is_none(),
            "a name still resolves"
        );
        assert!(
            get("boards/m/vias/v1.json")
                .unwrap()
                .contains("\"rail:vss\""),
            "clash::follow's part"
        );
    }

    #[test]
    fn a_waiver_follows_its_net_and_is_keyed_again() {
        let code = crate::error::Code::DrcClearance;
        let id = crate::board::drc::finding_id(code, "m", &["m:net:sda".into(), "R1/1".into()]);
        let f = files(&[
            ("blocks/main/nets/sda.json", json!({"name": "SDA"})),
            ("designs/main.json", json!({"root": "main"})),
            ("boards/m/board.json", json!({"design": "main"})),
            (
                "boards/m/rules.json",
                json!({"waivers": {id.clone(): {"code": code, "refs": ["m:net:sda", "R1/1"],
                                                "reason": "ok", "by": "agent"}}}),
            ),
        ]);
        let w = writes_over(
            &f,
            &Renamed::Net {
                block: "main".into(),
                old: "sda".into(),
                to: "i2c_sda".into(),
            },
        );
        let v = &written(&w)["boards/m/rules.json"];
        let want =
            crate::board::drc::finding_id(code, "m", &["m:net:i2c_sda".into(), "R1/1".into()]);
        assert!(v["waivers"].get(&want).is_some(), "{v}");
        assert!(v["waivers"].get(&id).is_none(), "{v}");
    }

    #[test]
    fn sims_reviews_and_comments_follow_a_net() {
        let code = crate::error::Code::NetSinglePin;
        let main = crate::id::Id::parse("main", "design").unwrap();
        let key = crate::erc::finding_id(code, &main, &["main:sda".into()]);
        let f = files(&[
            ("blocks/main/nets/sda.json", json!({"name": "SDA"})),
            ("designs/main.json", json!({"root": "main"})),
            (
                "sims/s1.json",
                json!({"ground": "rail:gnd", "probes": [{"net": "sda"}],
                       "sources": [{"at": ["R1/1", "R1/2", "sda"]}]}),
            ),
            (
                "comments/c1.json",
                json!({"pins": [{"ref": "main/sda"}, {"ref": "m:net:sda"}]}),
            ),
            (
                "review/r1.json",
                json!({"design": "main", "findings": {key.clone(): {"code": code,
                    "severity": "warning", "refs": ["main:sda"], "message": "m",
                    "status": "open"}}}),
            ),
        ]);
        let w = writes_over(
            &f,
            &Renamed::Net {
                block: "main".into(),
                old: "sda".into(),
                to: "i2c_sda".into(),
            },
        );
        for p in ["sims/s1.json", "comments/c1.json", "review/r1.json"] {
            let t =
                w.0.iter()
                    .find(|(q, _)| q == p)
                    .unwrap_or_else(|| panic!("{p}"))
                    .1
                    .clone()
                    .unwrap();
            assert!(
                !t.contains("\"sda\"") && !t.contains("/sda\"") && !t.contains(":sda\""),
                "{p}: {t}"
            );
        }
        let r = &written(&w)["review/r1.json"];
        let want = crate::erc::finding_id(code, &main, &["main:i2c_sda".into()]);
        assert!(r["findings"].get(&want).is_some(), "{r}");
        assert!(r["findings"].get(&key).is_none(), "{r}");
    }

    #[test]
    fn a_nets_pins_ports_buses_and_pair_follow_it_through_clash() {
        let f = files(&[
            (
                "blocks/b/components/r1.json",
                json!({"pins": {"1": "sda", "2": {"rail": "v3v3"}}}),
            ),
            (
                "blocks/b/block.json",
                json!({"buses": {"i2c": {"nets": ["sda", "scl"]}}}),
            ),
            (
                "blocks/b/nets/scl.json",
                json!({"name": "SCL", "pair": {"with": "sda"}}),
            ),
            ("blocks/b/nets/sda.json", json!({"name": "SDA"})),
            (
                "blocks/b/layout.json",
                json!({"buses": {"i2c": {"entries": [{"net": "sda"}]}}}),
            ),
            (
                "style.json",
                json!({"overrides": {"net/b/sda": {"colour": "#f00"}}}),
            ),
        ]);
        let w = writes_over(
            &f,
            &Renamed::Net {
                block: "b".into(),
                old: "sda".into(),
                to: "i2c_sda".into(),
            },
        );
        let paths: Vec<&str> = w.paths();
        assert!(paths.contains(&"blocks/b/nets/i2c_sda.json"), "{paths:?}");
        let del =
            w.0.iter()
                .find(|(p, _)| p == "blocks/b/nets/sda.json")
                .unwrap();
        assert!(del.1.is_none(), "the old file goes");
        for p in [
            "blocks/b/components/r1.json",
            "blocks/b/block.json",
            "blocks/b/nets/scl.json",
            "blocks/b/layout.json",
            "style.json",
        ] {
            let t =
                w.0.iter()
                    .find(|(q, _)| q == p)
                    .unwrap_or_else(|| panic!("{p}"))
                    .1
                    .clone()
                    .unwrap();
            assert!(t.contains("i2c_sda") && !t.contains("\"sda\""), "{p}: {t}");
        }
    }
}
