//! `ryueda git textconv`: a ryueda file as one sorted line per value, so
//! `git diff` shows what changed as values. A header names the kind and
//! format. Textconv sees one file, so it names other objects by ID;
//! `ryueda diff` (plan 4.B) resolves names. Anything that isn't a ryueda
//! JSON file comes back as it is.

use serde_json::{Map, Value};

/// The file as text for `git diff`.
pub fn textconv(bytes: &[u8]) -> Vec<u8> {
    textconv_named(bytes, None)
}

/// [`textconv`] of the file `name` (as Git hands it over: the file, or a
/// temporary copy named `XXXXXX_<basename>`): a board file's lines name
/// the object its file's name says (plan 14.B).
pub fn textconv_named(bytes: &[u8], name: Option<&str>) -> Vec<u8> {
    let Some(v) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|t| crate::canonical::parse(t).ok())
    else {
        return bytes.to_vec();
    };
    let (Some(kind), Some(o)) = (v.get("kind").and_then(Value::as_str), v.as_object()) else {
        return bytes.to_vec();
    };
    let format = v.get("format").map(one).unwrap_or_default();
    let mut lines = Vec::new();
    let mut last = Vec::new();
    let mut body: Map<String, Value> = o
        .iter()
        .filter(|(k, _)| *k != "kind" && *k != "format")
        .map(|(k, x)| (k.clone(), x.clone()))
        .collect();
    // ryupdm's settings and records read as ryupdm writes them.
    let flat = |at: &str, v: &Value, out: &mut Vec<String>| flatten(at, v, out);
    if ryupdm::git::textconv(kind, &mut body, &mut lines, &mut last, &flat) {
        flatten("", &Value::Object(body), &mut lines);
    } else {
        // Another repository's address without its credentials (#2687).
        if matches!(kind, crate::project::KIND | crate::project::LOCK_KIND) {
            body.values_mut().for_each(mask_addresses);
        }
        others(kind, key_of(name), body, &mut lines);
    }
    lines.sort();
    let mut out = format!("{kind} format {format}\n");
    for l in lines.into_iter().chain(last) {
        out.push_str(&l);
        out.push('\n');
    }
    out.into_bytes()
}

/// Masks each `url` in `v`, a part of a manifest or a lock.
fn mask_addresses(v: &mut Value) {
    let Value::Object(o) = v else { return };
    for (k, x) in o.iter_mut() {
        match x {
            Value::String(url) if k == "url" => {
                *url = ryu_doc::address::noted(url, crate::pdm::NAME)
            }
            x => mask_addresses(x),
        }
    }
}

/// The lines of a ryueda file of `kind`, unsorted.
fn others(kind: &str, key: Option<String>, body: Map<String, Value>, lines: &mut Vec<String>) {
    match kind {
        "ryueda.placement" => placement(&key, &body, lines),
        "ryueda.track" => track(&key, &body, lines),
        "ryueda.via" => via(&key, &body, lines),
        "ryueda.hole" => hole(&key, &body, lines),
        "ryueda.pour" => pour(&key, &body, lines),
        "ryueda.keepout" => each_member("keepout", &key, &body, lines),
        "ryueda.room" => each_member("room", &key, &body, lines),
        "ryueda.board-drawing" => each_member("drawing", &key, &body, lines),
        "ryueda.board" => board(&body, lines),
        "ryueda.board-rules" => rules(&body, lines),
        "ryueda.component" => component(&body, lines),
        "ryueda.block" => block(&body, lines),
        "ryueda.layout" => layout(&body, lines),
        "ryueda.symbol" => members(&body, &[("pins", "pin"), ("graphics", "graphic")], lines),
        "ryueda.footprint" => members(
            &body,
            &[
                ("pads", "pad"),
                ("graphics", "graphic"),
                ("keepouts", "keepout"),
            ],
            lines,
        ),
        "ryueda.board-document" => members(
            &body,
            &[
                ("sheets", "sheet"),
                ("views", "view"),
                ("annotations", "annotation"),
            ],
            lines,
        ),
        "ryueda.style" => style(&body, lines),
        "ryueda.net" | "ryueda.rail" => net(&body, lines),
        _ => flatten("", &Value::Object(body), lines),
    }
}

/// The object a board file's name says: its stem (a placement's is its
/// file name, `s1.u1`). A file under a board's object folder is the
/// working file itself, read whole: an ID may hold `_`. Anywhere else
/// it is Git's temporary copy, less its `XXXXXX_` prefix.
fn key_of(name: Option<&str>) -> Option<String> {
    let path = std::path::Path::new(name?);
    let base = path.file_name()?.to_str()?;
    let stem = base.strip_suffix(".json")?;
    let in_folder = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|f| f.to_str())
        .is_some_and(|f| crate::board::diff::KINDS.iter().any(|(_, d, _)| *d == f));
    let stem = match stem.split_once('_') {
        Some((pre, rest))
            if !in_folder && pre.len() == 6 && pre.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            rest
        }
        _ => stem,
    };
    Some(stem.to_owned())
}

/// Millidegrees as degrees: `90000` is `90`, `45500` is `45.5`.
fn deg(mdeg: i64) -> String {
    let s = if mdeg < 0 { "-" } else { "" };
    let n = mdeg.unsigned_abs();
    let frac = format!("{:03}", n % 1000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{s}{}", n / 1000)
    } else {
        format!("{s}{}.{frac}", n / 1000)
    }
}

/// `<word> <key>`, or `<word>` without a key.
fn named(word: &str, key: &Option<String>) -> String {
    match key {
        Some(k) => format!("{word} {k}"),
        None => word.to_owned(),
    }
}

/// `x mm, y mm` of a point `[x, y]`.
fn at(p: Option<&Value>) -> String {
    let n = |i: usize| {
        p.and_then(|p| p.get(i))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    format!("{}, {}", mm(n(0)), mm(n(1)))
}

/// A placement: its place as words, its other members by name.
fn placement(key: &Option<String>, o: &Map<String, Value>, out: &mut Vec<String>) {
    let occ = key
        .as_ref()
        .map(|k| crate::board::file::occurrence_of(k).unwrap_or_else(|| k.clone()));
    let side = o.get("side").and_then(Value::as_str).unwrap_or("top");
    let rot = o.get("rotation_mdeg").and_then(Value::as_i64).unwrap_or(0);
    out.push(format!(
        "{} = {side} at {}, {} deg",
        named("placed", &occ),
        at(o.get("at")),
        deg(rot)
    ));
    for (k, v) in o {
        match k.as_str() {
            "at" | "rotation_mdeg" | "side" => {}
            "constraints" => {
                for (i, c) in v.as_array().into_iter().flatten().enumerate() {
                    out.push(format!("constraint {i} = {}", one(c)));
                }
            }
            "fields" => {
                for (f, x) in v.as_object().into_iter().flatten() {
                    out.push(format!("field {f} = {}", one(x)));
                }
            }
            _ => out.push(format!("{k} = {}", one(v))),
        }
    }
}

/// Whether `o` says `locked: true`.
fn locked(o: &Map<String, Value>) -> &'static str {
    if o.get("locked") == Some(&Value::Bool(true)) {
        ", locked"
    } else {
        ""
    }
}

/// A track: its net, layer, width and shape on one line; its path's
/// edges whole on another.
fn track(key: &Option<String>, o: &Map<String, Value>, out: &mut Vec<String>) {
    let s = |k: &str| o.get(k).map(one).unwrap_or_default();
    let w = o.get("width_nm").and_then(Value::as_i64).unwrap_or(0);
    let shape = match (o.get("points").and_then(Value::as_array), o.get("path")) {
        (Some(p), _) => format!("{} points", p.len()),
        (None, Some(p)) => format!(
            "a path of {} edges",
            p["edges"].as_array().map_or(0, Vec::len)
        ),
        _ => "no points".into(),
    };
    let me = named("track", key);
    out.push(format!(
        "{me} = net {} on {}, {}, {shape}{}",
        s("net"),
        s("layer"),
        mm(w),
        locked(o)
    ));
    for (k, v) in o {
        if !["net", "layer", "width_nm", "points", "locked"].contains(&k.as_str()) {
            out.push(format!("{me} {k} = {}", one(v)));
        }
    }
}

/// A via: its net, place, drill, diameter, span and lock on one line.
fn via(key: &Option<String>, o: &Map<String, Value>, out: &mut Vec<String>) {
    let n = |k: &str| o.get(k).and_then(Value::as_i64).unwrap_or(0);
    let mut s = format!(
        "{} = net {} at {}, drill {}, diameter {}",
        named("via", key),
        o.get("net").map(one).unwrap_or_default(),
        at(o.get("at")),
        mm(n("drill_nm")),
        mm(n("diameter_nm"))
    );
    if o.contains_key("from") || o.contains_key("to") {
        let l = |k: &str, d: &str| o.get(k).map(one).unwrap_or_else(|| d.to_owned());
        s.push_str(&format!(", {} to {}", l("from", "top"), l("to", "bottom")));
    }
    s.push_str(locked(o));
    out.push(s);
    for (k, v) in o {
        if ![
            "net",
            "at",
            "drill_nm",
            "diameter_nm",
            "from",
            "to",
            "locked",
        ]
        .contains(&k.as_str())
        {
            out.push(format!("{} {k} = {}", named("via", key), one(v)));
        }
    }
}

/// A hole: its place and drill, and what a plated one adds.
fn hole(key: &Option<String>, o: &Map<String, Value>, out: &mut Vec<String>) {
    let d = o.get("drill_nm").and_then(Value::as_i64).unwrap_or(0);
    out.push(format!(
        "{} = at {}, drill {}",
        named("hole", key),
        at(o.get("at")),
        mm(d)
    ));
    if let Some(pad) = o.get("pad_nm").and_then(Value::as_i64) {
        out.push(format!("{} plated, pad {}", named("hole", key), mm(pad)));
    } else if o.contains_key("plated") {
        out.push(format!("{} plated, no pad", named("hole", key)));
    }
    for k in ["net", "unused", "tented"] {
        if let Some(v) = o.get(k) {
            out.push(format!("{} {k} = {}", named("hole", key), one(v)));
        }
    }
}

/// A pour: its net, layer and priority on one line, the rest by member.
fn pour(key: &Option<String>, o: &Map<String, Value>, out: &mut Vec<String>) {
    let p = o.get("priority").and_then(Value::as_i64).unwrap_or(0);
    let me = named("pour", key);
    out.push(format!(
        "{me} = net {} on {}, priority {p}",
        o.get("net").map(one).unwrap_or_default(),
        o.get("layer").map(one).unwrap_or_default()
    ));
    for (k, v) in o {
        if !["net", "layer", "priority"].contains(&k.as_str()) {
            out.push(format!("{me} {k} = {}", one(v)));
        }
    }
}

/// Every member of a keepout or drawing, one line each.
fn each_member(word: &str, key: &Option<String>, o: &Map<String, Value>, out: &mut Vec<String>) {
    for (k, v) in o {
        out.push(format!("{} {k} = {}", named(word, key), one(v)));
    }
}

/// `board.json`: its name, design and preset on one line, each cutout
/// and stackup layer on its own.
fn board(o: &Map<String, Value>, out: &mut Vec<String>) {
    let s = |k: &str| o.get(k).map(one).unwrap_or_default();
    out.push(format!(
        "board = {}, design {}, preset {}",
        s("name"),
        s("design"),
        s("preset")
    ));
    for (k, v) in o {
        match k.as_str() {
            "name" | "design" | "preset" => {}
            "cutouts" => {
                for (i, c) in v.as_array().into_iter().flatten().enumerate() {
                    out.push(format!("cutout {i} = {}", one(c)));
                }
            }
            "stackup" => {
                for (i, l) in v["layers"].as_array().into_iter().flatten().enumerate() {
                    out.push(format!("stackup layer {i} = {}", one(l)));
                }
            }
            _ => out.push(format!("{k} = {}", one(v))),
        }
    }
}

/// `rules.json`: defaults and classes by key, each waiver on a line.
fn rules(o: &Map<String, Value>, out: &mut Vec<String>) {
    for (k, v) in o {
        match k.as_str() {
            "defaults" => flatten("defaults", v, out),
            "classes" => {
                for (c, x) in v.as_object().into_iter().flatten() {
                    flatten(&format!("class {c}"), x, out);
                }
            }
            "waivers" => {
                for (id, w) in v.as_object().into_iter().flatten() {
                    let refs: Vec<String> = w["refs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(one)
                        .collect();
                    out.push(format!(
                        "waiver {id} = {} on {} by {}: {}",
                        one(&w["code"]),
                        refs.join(" "),
                        one(&w["by"]),
                        one(&w["reason"])
                    ));
                    if let Some(l) = w.get("limit") {
                        out.push(format!("waiver {id} limit = {}", one(l)));
                    }
                }
            }
            _ => flatten(k, v, out),
        }
    }
}

/// A value on one line: strings bare, arrays of scalars joined by `, `,
/// anything else as compact JSON.
fn one(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) if a.iter().all(|x| !x.is_object() && !x.is_array()) => {
            a.iter().map(one).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

/// Every scalar under `v` as `path = value`, objects by key (`a.b`);
/// arrays are one value.
fn flatten(at: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) if !o.is_empty() => {
            for (k, x) in o {
                let path = if at.is_empty() {
                    k.clone()
                } else {
                    format!("{at}.{k}")
                };
                flatten(&path, x, out);
            }
        }
        _ if at.is_empty() => {}
        other => out.push(format!("{at} = {}", one(other))),
    }
}

/// A library reference `{library?, id}`: `<library>/<id>`, `self` for the
/// file's own library.
fn libref(v: &Value) -> String {
    let lib = v.get("library").and_then(Value::as_str).unwrap_or("self");
    format!("{lib}/{}", v.get("id").map(one).unwrap_or_default())
}

/// What a pin or a port connects to.
fn node(v: &Value) -> String {
    match v {
        Value::String(s) if s == "nc" => "nc".to_owned(),
        Value::String(id) => format!("net {id}"),
        Value::Object(o) if o.contains_key("rail") => format!("rail {}", one(&o["rail"])),
        Value::Object(o) if o.contains_key("port") => format!("port {}", one(&o["port"])),
        other => other.to_string(),
    }
}

fn component(o: &Map<String, Value>, out: &mut Vec<String>) {
    for (k, v) in o {
        match k.as_str() {
            "of" | "footprint" => out.push(format!("{k} = {}", libref(v))),
            "pins" => {
                for (pin, n) in v.as_object().into_iter().flatten() {
                    out.push(format!("pin {pin} = {}", node(n)));
                }
            }
            _ => flatten(k, v, out),
        }
    }
}

fn net(o: &Map<String, Value>, out: &mut Vec<String>) {
    for (k, v) in o {
        match (k.as_str(), v.get("with"), v.get("polarity")) {
            ("pair", Some(w), Some(p)) => out.push(format!("pair = {} ({})", one(w), one(p))),
            _ => flatten(k, v, out),
        }
    }
}

fn block(o: &Map<String, Value>, out: &mut Vec<String>) {
    for (k, v) in o {
        match k.as_str() {
            "ports" => {
                for (id, p) in v.as_object().into_iter().flatten() {
                    let mut what = vec![p.get("direction").map(one).unwrap_or_default()];
                    what.extend(p.get("voltage").map(one));
                    out.push(format!(
                        "port {id} = {} ({})",
                        p.get("name").map(one).unwrap_or_default(),
                        what.join(", ")
                    ));
                }
            }
            "buses" => {
                for (id, b) in v.as_object().into_iter().flatten() {
                    let nets = b.get("nets").map(one).unwrap_or_default();
                    out.push(format!(
                        "bus {id} = {}: {nets}",
                        b.get("name").map(one).unwrap_or_default()
                    ));
                }
            }
            _ => flatten(k, v, out),
        }
    }
}

/// Members of a map one line each (`pin 1 = {…}`), the rest flattened.
fn members(o: &Map<String, Value>, maps: &[(&str, &str)], out: &mut Vec<String>) {
    for (k, v) in o {
        match maps.iter().find(|(m, _)| m == k) {
            Some((_, word)) => {
                for (id, x) in v.as_object().into_iter().flatten() {
                    out.push(format!("{word} {id} = {x}"));
                }
            }
            None => flatten(k, v, out),
        }
    }
}

fn style(o: &Map<String, Value>, out: &mut Vec<String>) {
    for (k, v) in o {
        match k.as_str() {
            // Order sets specificity: one numbered line per rule.
            "rules" => {
                for (i, r) in v.as_array().into_iter().flatten().enumerate() {
                    out.push(format!("rule {:03} = {r}", i + 1));
                }
            }
            "overrides" => {
                for (key, x) in v.as_object().into_iter().flatten() {
                    out.push(format!("override {key} = {x}"));
                }
            }
            "locks" => out.push(format!("locks = {}", one(v))),
            _ => flatten(k, v, out),
        }
    }
}

/// Nanometres as exact millimetres: `50800000` is `50.8 mm`.
pub(crate) fn mm(nm: i64) -> String {
    let sign = if nm < 0 { "-" } else { "" };
    let n = nm.unsigned_abs();
    let (whole, frac) = (n / 1_000_000, n % 1_000_000);
    let frac = format!("{frac:06}");
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{sign}{whole} mm")
    } else {
        format!("{sign}{whole}.{frac} mm")
    }
}

/// A layout in ryusch's key space (`ryusch::merge::Key`): a part's place
/// as words, every other key as JSON on one line.
fn layout(o: &Map<String, Value>, out: &mut Vec<String>) {
    for (section, v) in o {
        let entries = v.as_object().cloned().unwrap_or_default();
        match section.as_str() {
            "placed" => {
                for (part, p) in &entries {
                    let at = p.get("at").and_then(Value::as_array);
                    let xy: Vec<String> = at
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64)
                        .map(mm)
                        .collect();
                    let mut s = format!(
                        "placed/{part} = sheet {} at {}",
                        p.get("sheet").map(one).unwrap_or_default(),
                        xy.join(", ")
                    );
                    s.push_str(&format!(
                        ", {} deg",
                        p.get("rotation").and_then(Value::as_u64).unwrap_or(0)
                    ));
                    for flag in ["mirror", "held"] {
                        if p.get(flag) == Some(&Value::Bool(true)) {
                            s.push_str(&format!(", {flag}"));
                        }
                    }
                    out.push(s);
                }
            }
            "labels" => {
                for (net, list) in &entries {
                    for l in list.as_array().into_iter().flatten() {
                        out.push(format!(
                            "labels/{net}|{} = {l}",
                            l.get("on").map(one).unwrap_or_default()
                        ));
                    }
                }
            }
            "routes" | "buses" => {
                for (key, by_sheet) in &entries {
                    for (sheet, x) in by_sheet.as_object().into_iter().flatten() {
                        out.push(format!("{section}/{key}|{sheet} = {x}"));
                    }
                }
            }
            "instructions" => {
                for (id, i) in &entries {
                    out.push(format!("instruction {id} = {i}"));
                }
            }
            _ => {
                for (key, x) in &entries {
                    out.push(format!("{section}/{key} = {x}"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_rules_show_8c_fields_as_values() {
        let v = serde_json::json!({"kind": "ryueda.board-rules", "format": 1,
            "classes": {"hs": {"pair": {"gap_nm": 150000, "skew_max_nm": 50000},
                               "length": {"match_nm": 1000000}, "tune": {"amplitude_nm": 600000},
                               "layers": {"top": {"track_width_nm": 300000}},
                               "impedance_tolerance_ppm": 50000}}});
        let text = String::from_utf8(textconv(crate::canonical::to_string(&v).as_bytes())).unwrap();
        for want in [
            "pair.gap_nm",
            "pair.skew_max_nm",
            "length.match_nm",
            "tune.amplitude_nm",
            "layers.top.track_width_nm",
            "impedance_tolerance_ppm",
        ] {
            assert!(text.contains(want), "{want} in {text}");
        }
    }

    #[test]
    fn a_lock_reads_label_by_label() {
        let t = conv(
            r#"{"format": 1, "kind": "ryueda.lock", "projects": {"11111111111111111111111111111111":
            {"labels": {"r/A": {"commit": "aa", "content": "cc"}}, "path": "", "release_branch": "main", "url": "file:///l", "via": []}}}"#,
        );
        assert!(t.starts_with("ryueda.lock format 1\n"), "{t}");
        assert!(t.contains("r/A"), "{t}");
        assert!(t.contains("aa"), "{t}");
    }

    #[test]
    fn release_records_read_as_ryupdm_writes_them() {
        let v = serde_json::json!({"built_with": {"commit": "c", "product": "ryueda", "version": "0.5.0"},
            "content": "ab", "format": 2, "kind": "ryupdm.release", "label": "A", "part": "d",
            "project": "p", "properties": {}, "released_by": {"name": "Ann", "participant": "agent"},
            "results": {"erc": "e1", "netlist": "n1"}, "supersedes": null});
        let text = String::from_utf8(textconv(crate::canonical::to_string(&v).as_bytes())).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "ryupdm.release format 2");
        assert!(
            lines.iter().any(|l| l.starts_with("released_by = Ann")),
            "{text}"
        );
        // Results come last, after the sorted lines.
        assert_eq!(
            &lines[lines.len() - 2..],
            ["results.erc = e1", "results.netlist = n1"],
            "{text}"
        );
    }

    /// An ID with a six-character prefix and `_` is read whole when the
    /// file is a board's own (review of #1356); Git's temporary copy
    /// elsewhere still loses its `XXXXXX_`.
    #[test]
    fn an_id_like_gits_prefix_is_kept_in_a_board_folder() {
        assert_eq!(
            key_of(Some("boards/main/tracks/abcdef_x.json")).as_deref(),
            Some("abcdef_x")
        );
        assert_eq!(
            key_of(Some("/w/boards/main/placements/abcdef_x.u1.json")).as_deref(),
            Some("abcdef_x.u1")
        );
        assert_eq!(
            key_of(Some("/tmp/Ab12Cd_abcdef_x.json")).as_deref(),
            Some("abcdef_x")
        );
        assert_eq!(key_of(Some("/tmp/Ab12Cd_t3.json")).as_deref(), Some("t3"));
        let track = serde_json::json!({"kind": "ryueda.track", "format": 1, "net": "gnd",
            "layer": "top", "width_nm": 250_000, "points": [[0, 0], [1, 0]]});
        let bytes = crate::canonical::to_string(&track);
        let working = String::from_utf8(textconv_named(
            bytes.as_bytes(),
            Some("boards/main/tracks/abcdef_x.json"),
        ))
        .unwrap();
        let old = String::from_utf8(textconv_named(
            bytes.as_bytes(),
            Some("/tmp/Zz99Yy_abcdef_x.json"),
        ))
        .unwrap();
        assert!(working.contains("track abcdef_x = "), "{working}");
        assert_eq!(working, old);
    }

    fn conv(json: &str) -> String {
        String::from_utf8(textconv(json.as_bytes())).unwrap()
    }

    #[test]
    fn board_files_read_by_reference() {
        let t = |name: &str, v: serde_json::Value| -> String {
            String::from_utf8(textconv_named(
                crate::canonical::to_string(&v).as_bytes(),
                Some(name),
            ))
            .unwrap()
        };
        assert_eq!(
            t(
                "/tmp/Ab12Cd_s1.u1.json",
                serde_json::json!({"kind": "ryueda.placement", "format": 1,
                    "at": [12_700_000, 3_200_000], "rotation_mdeg": 90_000})
            ),
            "ryueda.placement format 1\nplaced s1/u1 = top at 12.7 mm, 3.2 mm, 90 deg\n"
        );
        assert_eq!(
            t(
                "t3.json",
                serde_json::json!({"kind": "ryueda.track", "format": 1, "net": "gnd",
                    "layer": "top", "width_nm": 250_000, "points": [[0, 0], [1, 0], [1, 1]]})
            ),
            "ryueda.track format 1\ntrack t3 = net gnd on top, 0.25 mm, 3 points\n"
        );
        let via = t(
            "v1.json",
            serde_json::json!({"kind": "ryueda.via", "format": 2, "net": "gnd",
                "at": [1_000_000, 2_000_000], "drill_nm": 300_000, "diameter_nm": 600_000,
                "from": "top", "to": "in1", "locked": true}),
        );
        assert!(
            via.contains(
                "via v1 = net gnd at 1 mm, 2 mm, drill 0.3 mm, diameter 0.6 mm, top to in1, locked"
            ),
            "{via}"
        );
        let pour = t(
            "p1.json",
            serde_json::json!({"kind": "ryueda.pour", "format": 1, "net": "gnd",
                "layer": "bottom", "priority": 2, "whole": true}),
        );
        assert!(
            pour.contains("pour p1 = net gnd on bottom, priority 2")
                && pour.contains("pour p1 whole = true"),
            "{pour}"
        );
        let board = t(
            "board.json",
            serde_json::json!({"design": "d", "format": 1, "kind": "ryueda.board", "name": "B",
                "outline": {"edges": [], "start": [0, 0]}, "preset": "jlc-2l"}),
        );
        assert!(
            board.contains("board = B, design d, preset jlc-2l\n"),
            "{board}"
        );
        let rules = t(
            "rules.json",
            serde_json::json!({"kind": "ryueda.board-rules", "format": 1,
                "waivers": {"w1": {"code": "drc_clearance", "refs": ["b:R1", "b:R2"],
                    "reason": "spaced by hand", "by": "ann"}}}),
        );
        assert!(
            rules.contains("waiver w1 = drc_clearance on b:R1 b:R2 by ann: spaced by hand"),
            "{rules}"
        );
        // No name: the key is left out.
        assert_eq!(
            conv(r#"{"kind":"ryueda.hole","format":1,"at":[0,0],"drill_nm":1000000}"#),
            "ryueda.hole format 1\nhole = at 0 mm, 0 mm, drill 1 mm\n"
        );
    }

    #[test]
    fn a_component_reads_by_pin() {
        let t = conv(
            r#"{"format": 2, "kind": "ryueda.component", "of": {"id": "r_0402"},
            "refdes": "R5", "value": "10k", "footprint": {"library": "passives", "id": "r0402"},
            "parameters": {"tol": "1%"}, "pins": {"1": "4k2m9x0q1a", "2": {"rail": "gnd"}, "3": "nc", "4": {"port": "p1"}},
            "tags": ["dnp", "hv"], "refdes_locked": true}"#,
        );
        assert_eq!(
            t,
            "ryueda.component format 2\n\
footprint = passives/r0402\n\
of = self/r_0402\n\
parameters.tol = 1%\n\
pin 1 = net 4k2m9x0q1a\n\
pin 2 = rail gnd\n\
pin 3 = nc\n\
pin 4 = port p1\n\
refdes = R5\n\
refdes_locked = true\n\
tags = dnp, hv\n\
value = 10k\n"
        );
    }

    #[test]
    fn a_layout_reads_by_key() {
        let t = conv(
            r#"{"format": 4, "kind": "ryueda.layout",
            "placed": {"R5": {"sheet": "s1", "at": [50800000, 25400000], "rotation": 90}},
            "labels": {"n1": [{"sheet": "s1", "at": [1, 2], "side": "left", "kind": "local", "on": "R5/1", "text": "SDA"}]},
            "instructions": {"i3": {"beside": {"parts": ["U1"], "of": "U2", "side": "left"}}}}"#,
        );
        assert!(t.starts_with("ryueda.layout format 4\n"), "{t}");
        assert!(
            t.contains("placed/R5 = sheet s1 at 50.8 mm, 25.4 mm, 90 deg\n"),
            "{t}"
        );
        assert!(t.contains("labels/n1|R5/1 = "), "{t}");
        assert!(t.contains("instruction i3 = "), "{t}");
    }

    #[test]
    fn a_block_reads_ports_and_buses() {
        let t = conv(
            r#"{"format": 1, "kind": "ryueda.block", "name": "power",
            "ports": {"p1": {"name": "VIN", "direction": "power", "voltage": "5 V"}},
            "buses": {"b1": {"name": "I2C", "nets": ["n1", "n2"]}}}"#,
        );
        assert!(t.contains("port p1 = VIN (power, 5 V)\n"), "{t}");
        assert!(t.contains("bus b1 = I2C: n1, n2\n"), "{t}");
        assert!(t.contains("name = power\n"), "{t}");
    }

    #[test]
    fn symbols_footprints_and_styles_read_by_member() {
        let s = conv(
            r#"{"format": 1, "kind": "ryueda.symbol", "name": "R", "units": 1,
            "pins": {"1": {"name": "", "type": "passive", "at": [0, 0], "side": 0, "length_nm": 2540000}},
            "graphics": {"g1": {"rect": {"from": [0, 0], "to": [1, 1]}}}}"#,
        );
        assert!(s.contains("pin 1 = {"), "{s}");
        assert!(s.contains("graphic g1 = {"), "{s}");
        let f = conv(
            r#"{"format": 1, "kind": "ryueda.footprint", "pads": {"p1": {"number": "1"}}, "graphics": {}}"#,
        );
        assert!(f.contains("pad p1 = {\"number\":\"1\"}\n"), "{f}");
        let st = conv(
            r##"{"format": 1, "kind": "ryueda.style", "palette": {"ink": "#000000"},
            "rules": [{"select": "net", "set": {"width": 1}}, {"select": "part", "set": {}}], "locks": ["ink"]}"##,
        );
        assert!(st.contains("palette.ink = #000000\n"), "{st}");
        assert!(st.contains("rule 001 = {"), "{st}");
        assert!(st.contains("rule 002 = {"), "{st}");
        assert!(st.contains("locks = ink\n"), "{st}");
    }

    #[test]
    fn anything_else_flattens_and_non_json_comes_back() {
        let t = conv(
            r#"{"format": 1, "kind": "ryueda.net", "name": "SDA", "pair": {"with": "x", "polarity": "p"}}"#,
        );
        assert_eq!(t, "ryueda.net format 1\nname = SDA\npair = x (p)\n");
        let m = conv(
            r#"{"format": 1, "kind": "ryueda.project", "project": "ab", "libraries": {"passives": {"path": "../lib"}}}"#,
        );
        assert!(m.contains("libraries.passives.path = ../lib\n"), "{m}");
        assert_eq!(
            textconv(b"library/models/** binary\n"),
            b"library/models/** binary\n"
        );
        assert_eq!(textconv(b"{not json"), b"{not json");
    }

    #[test]
    fn a_document_reads_a_line_per_sheet_view_and_annotation() {
        let doc = br#"{"annotations":{"d1":{"a":"outline","extent":"x","type":"linear","view":"v1"}},"format":1,"kind":"ryueda.board-document","name":"Fab","sheets":{"s1":{"size":"ansi_b"}},"type":"fabrication","views":{"v1":{"at":[1,2],"content":"fabrication","sheet":"s1"}}}"#;
        let text =
            String::from_utf8(textconv_named(doc, Some("boards/b/documents/fab.json"))).unwrap();
        assert!(text.contains("sheet s1 = "), "{text}");
        assert!(text.contains("view v1 = "), "{text}");
        assert!(text.contains("annotation d1 = "), "{text}");
        assert!(text.contains("name = Fab\n"), "{text}");
    }
}
