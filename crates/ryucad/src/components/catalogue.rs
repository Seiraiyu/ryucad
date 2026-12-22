//! What the machine's catalogue cache answers (ryucad 46.E): `components
//! sources`, `search` and `show`. They read only the cache, never the
//! network. A series asked of it that was never synced here, or that is
//! older than `components.max_age`, is a `components_cache_stale`
//! warning that names the sync to run.

use super::cache::{self, Model, Series};
use super::{CONNECTORS, Connector, by_supplier, decode};
use crate::doc::component::{Component, End};
use crate::doc::components::{COMPONENTS, Components, skeleton};
use crate::error::{Code, Error, Result};
use crate::units::{Quantity, Unit};
use ryueda_parts::time::rfc3339;
use serde_json::{Value, json};
use std::path::Path;

/// Seconds in a day.
pub const DAY: u64 = 86_400;

/// The `components.max_age` preference, in seconds.
pub fn max_age() -> u64 {
    crate::config::user("components.max_age")
        .as_u64()
        .unwrap_or(30 * DAY)
}

fn age_days(now: u64, at: u64) -> u64 {
    now.saturating_sub(at) / DAY
}

/// `components_cache_stale` warnings for `conn`'s series as found: each
/// with when it was fetched, or `None` when it was never synced here.
pub fn warnings_for(
    conn: &Connector,
    seen: &[(String, Option<u64>)],
    now: u64,
    max_age: u64,
) -> Vec<Value> {
    let missing: Vec<String> = seen
        .iter()
        .filter(|(_, at)| at.is_none())
        .map(|(s, _)| s.clone())
        .collect();
    let old: Vec<(String, u64)> = seen
        .iter()
        .filter_map(|(s, at)| {
            at.filter(|t| now.saturating_sub(*t) > max_age)
                .map(|t| (s.clone(), t))
        })
        .collect();
    let command = |list: &[String]| {
        if list.iter().all(|s| conn.decoded.contains(&s.as_str())) {
            "ryucad components sync".to_owned()
        } else {
            let mut c = "ryucad components sync".to_owned();
            for s in list {
                c.push_str(&format!(" --series {s}"));
            }
            c
        }
    };
    let mut out = Vec::new();
    if !missing.is_empty() {
        let c = command(&missing);
        out.push(json!({"code": "components_cache_stale", "source": conn.name, "reason": "missing",
            "series": missing, "command": c,
            "message": format!("{} of {} {} never been synced on this machine: run {c}",
                missing.join(", "), conn.supplier, if missing.len() == 1 { "has" } else { "have" })}));
    }
    if !old.is_empty() {
        let list: Vec<String> = old.iter().map(|(s, _)| s.clone()).collect();
        let days = old
            .iter()
            .map(|(_, t)| age_days(now, *t))
            .max()
            .unwrap_or(0);
        let c = command(&list);
        out.push(
            json!({"code": "components_cache_stale", "source": conn.name, "reason": "stale",
            "series": list, "age_days": days, "command": c,
            "message": format!("{} of {} {} {days} days old in this machine's cache: run {c}",
                list.join(", "), conn.supplier, if list.len() == 1 { "is" } else { "are up to" })}),
        );
    }
    out
}

/// `components.sources`: each source, its index, and the series synced here.
pub fn sources(root: &Path, now: u64, max_age: u64) -> Result<Value> {
    let (mut out, mut warnings) = (Vec::new(), Vec::new());
    for c in &CONNECTORS {
        let index = cache::read_index(root, c.name)?;
        let (mut synced, mut seen) = (Vec::new(), Vec::new());
        for code in cache::synced(root, c.name)? {
            let Some(s) = cache::read_series(root, c.name, &code)? else {
                continue;
            };
            synced.push(
                json!({"series": code, "title": s.title, "models": s.models.len(),
                "fetched_at": rfc3339(s.fetched_at), "age_days": age_days(now, s.fetched_at),
                "decoded": c.decoded.contains(&code.as_str())}),
            );
            seen.push((code, Some(s.fetched_at)));
        }
        for d in c.decoded {
            if !seen.iter().any(|(s, _)| s == d) {
                seen.push((d.to_string(), None));
            }
        }
        warnings.extend(warnings_for(c, &seen, now, max_age));
        out.push(json!({"source": c.name, "supplier": c.supplier, "site": c.site, "decoded": c.decoded,
            "index": index.map(|i| json!({"fetched_at": rfc3339(i.fetched_at), "listed": i.series.len()})),
            "synced": synced}));
    }
    let mut v = json!({"cache": root.display().to_string(), "max_age": max_age, "sources": out});
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    Ok(v)
}

/// What `components.search` asks.
#[derive(Clone, Debug, Default)]
pub struct Query {
    pub supplier: Option<String>,
    pub family: Option<String>,
    /// The series to read; by default each source's decoded series and
    /// every other series synced here.
    pub series: Vec<String>,
    /// `NAME=VALUE`, or `NAME>=VALUE` (`<=`, `>`, `<`) for a length.
    pub conditions: Vec<String>,
    pub limit: Option<u64>,
}

/// Hits a search answers unless asked for more.
pub const LIMIT: u64 = 20;
/// Names compared as text, only with `=`.
const TEXT: [&str; 6] = ["mpn", "series", "size", "family", "supplier", "code"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Eq,
    Ge,
    Le,
    Gt,
    Lt,
}

struct Cond {
    name: String,
    op: Op,
    value: String,
}

fn condition(t: &str) -> Result<Cond> {
    let bad = |why: &str| {
        Error::new(Code::InvalidParam, format!("{t:?}: {why}"))
            .with("param", "conditions")
            .with("value", t)
    };
    for (s, op) in [
        (">=", Op::Ge),
        ("<=", Op::Le),
        ("=", Op::Eq),
        (">", Op::Gt),
        ("<", Op::Lt),
    ] {
        if let Some(i) = t.find(s) {
            let (name, value) = (t[..i].trim(), t[i + s.len()..].trim());
            if name.is_empty() || value.is_empty() {
                continue;
            }
            if op != Op::Eq && (TEXT.contains(&name) || name == "thread") {
                return Err(
                    bad(&format!("{name} is compared only with =")).with("reason", "not_a_length")
                );
            }
            return Ok(Cond {
                name: name.to_owned(),
                op,
                value: value.to_owned(),
            });
        }
    }
    Err(bad(
        "a condition is NAME=VALUE, or a length NAME>=VALUE (<=, >, <): thread=M3, length>=8mm",
    ))
}

/// A length in metres: a bare number is millimetres.
fn length(t: &str) -> Option<f64> {
    Quantity::parse(t, Unit::Mm).ok().map(|q| q.si())
}

fn holds(hit: &Value, c: &Cond) -> bool {
    let same = |v: &Value| v.as_str().is_some_and(|t| t.eq_ignore_ascii_case(&c.value));
    match c.name.as_str() {
        // iso_metric:M3 is thread=M3 and thread=iso_metric:M3.
        "thread" => {
            same(&hit["thread"])
                || hit["thread"]
                    .as_str()
                    .and_then(|t| t.rsplit(':').next())
                    .is_some_and(|s| s.eq_ignore_ascii_case(&c.value))
        }
        n if TEXT.contains(&n) => same(&hit[n]),
        n => {
            let Some(have) = hit["dimensions"]
                .get(n)
                .or_else(|| hit["params"].get(n))
                .or_else(|| hit["attributes"].get(n))
                .and_then(Value::as_str)
            else {
                return false;
            };
            if c.op == Op::Eq && have.eq_ignore_ascii_case(&c.value) {
                return true;
            }
            // Within a nanometre, as lengths are compared elsewhere.
            const EPS: f64 = 1e-9;
            match (length(have), length(&c.value)) {
                (Some(a), Some(b)) => match c.op {
                    Op::Eq => (a - b).abs() <= EPS,
                    Op::Ge => a >= b - EPS,
                    Op::Le => a <= b + EPS,
                    Op::Gt => a > b + EPS,
                    Op::Lt => a < b - EPS,
                },
                _ => false,
            }
        }
    }
}

/// A model as search and show answer it: the cache's numbers, and what
/// its decoder reads.
pub fn hit(conn: &Connector, s: &Series, m: &Model) -> Value {
    let breaks: Vec<Value> = m
        .prices
        .iter()
        .map(|b| json!({"quantity": b.quantity, "unit": b.unit}))
        .collect();
    let mut v = json!({"mpn": m.mpn, "supplier": conn.supplier, "source": conn.name, "series": s.series,
        "code": m.code, "title": s.title, "params": m.params, "attributes": s.attributes,
        "price": {"currency": s.currency, "breaks": breaks},
        "fetched_at": rfc3339(s.fetched_at), "url": s.url, "datasheet": s.datasheet});
    match (conn.decode)(&m.mpn) {
        Some(d) => {
            v["decoded"] = json!(true);
            v["size"] = json!(d.size);
            v["family"] = json!(d.family);
            v["dimensions"] = Value::Object(d.dimensions);
            if let Some(t) = d.thread {
                v["thread"] = json!(t);
            }
            if let Some(e) = d.ends {
                v["ends"] = json!(e);
            }
        }
        None => v["decoded"] = json!(false),
    }
    v
}

/// `components.search`: models in the cache by family, series and conditions.
pub fn search(root: &Path, q: &Query, now: u64, max_age: u64) -> Result<Value> {
    let conds = q
        .conditions
        .iter()
        .map(|c| condition(c))
        .collect::<Result<Vec<_>>>()?;
    if let Some(f) = &q.family
        && crate::doc::component::family(f).is_none()
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("there is no component family {f}"),
        )
        .with("param", "family")
        .with("known", crate::doc::component::family_names()));
    }
    let conns: Vec<&Connector> = match &q.supplier {
        Some(s) => vec![by_supplier(s).ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                format!("ryucad has no catalogue of {s}"),
            )
            .with("param", "supplier")
            .with(
                "known",
                CONNECTORS.iter().map(|c| c.supplier).collect::<Vec<_>>(),
            )
        })?],
        None => CONNECTORS.iter().collect(),
    };
    let limit = q.limit.unwrap_or(LIMIT).clamp(1, 1000) as usize;
    let (mut hits, mut total, mut warnings) = (Vec::new(), 0u64, Vec::new());
    for c in conns {
        let codes: Vec<String> = if q.series.is_empty() {
            let mut v: Vec<String> = c.decoded.iter().map(|s| s.to_string()).collect();
            for s in cache::synced(root, c.name)? {
                if !v.contains(&s) {
                    v.push(s);
                }
            }
            v
        } else {
            q.series.clone()
        };
        let mut seen = Vec::new();
        for code in &codes {
            let s = cache::read_series(root, c.name, code)?;
            seen.push((code.clone(), s.as_ref().map(|s| s.fetched_at)));
            let Some(s) = s else { continue };
            for m in &s.models {
                let h = hit(c, &s, m);
                if q.family.as_ref().is_some_and(|f| h["family"] != f.as_str()) {
                    continue;
                }
                if !conds.iter().all(|k| holds(&h, k)) {
                    continue;
                }
                total += 1;
                if hits.len() < limit {
                    hits.push(h);
                }
            }
        }
        warnings.extend(warnings_for(c, &seen, now, max_age));
    }
    let mut v = json!({"hits": hits, "total": total, "limit": limit});
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    Ok(v)
}

/// The synced series whose code begins `mpn` (the longest), for a part
/// number no decoder reads.
pub(crate) fn among(root: &Path, mpn: &str) -> Result<Option<(&'static Connector, String)>> {
    let mut best: Option<(&'static Connector, String)> = None;
    for c in &CONNECTORS {
        for code in cache::synced(root, c.name)? {
            if mpn.starts_with(&format!("{code}-"))
                && best.as_ref().is_none_or(|(_, b)| code.len() > b.len())
            {
                best = Some((c, code));
            }
        }
    }
    Ok(best)
}

/// `components.show`: one model, what its number says, and what
/// components.json must still give to place it (the entry to add).
pub fn show(
    root: &Path,
    mpn: &str,
    table: Option<&Components>,
    now: u64,
    max_age: u64,
) -> Result<Value> {
    let found = match decode(mpn) {
        Some((c, d)) => Some((c, d.series.clone(), Some(d))),
        None => among(root, mpn)?.map(|(c, s)| (c, s, None)),
    };
    let Some((conn, code, decoded)) = found else {
        return Err(Error::new(
            Code::NotFound,
            format!("{mpn} isn't in this machine's catalogue cache, and no decoder reads it: run ryucad components sync --series SERIES with its series, then show it again"),
        )
        .with("mpn", mpn));
    };
    let s = cache::read_series(root, conn.name, &code)?;
    let mut v = match &s {
        Some(s) => match s.model(mpn) {
            Some(m) => hit(conn, s, m),
            None => {
                return Err(Error::new(
                    Code::NotFound,
                    format!("{}'s {code} doesn't list {mpn} (synced {}): check the part number, or sync again",
                        conn.supplier, rfc3339(s.fetched_at)),
                )
                .with("mpn", mpn)
                .with("series", &code));
            }
        },
        None => {
            let d = decoded
                .as_ref()
                .expect("an undecoded part number is found only in the cache");
            json!({"mpn": mpn, "supplier": conn.supplier, "source": conn.name, "series": code,
                   "decoded": true, "size": d.size, "family": d.family, "dimensions": d.dimensions,
                   "thread": d.thread, "ends": d.ends, "datasheet": (conn.datasheet)(&code)})
        }
    };
    if v["decoded"] == true {
        let fam = crate::doc::component::family(v["family"].as_str().unwrap_or_default())
            .expect("a decoded family is ryucad's");
        let size = v["size"].as_str().unwrap_or_default().to_owned();
        let ends = v["ends"].as_array().and_then(|e| {
            let e: Option<Vec<End>> = e.iter().map(|x| x.as_str().and_then(End::parse)).collect();
            e.and_then(|e| <[End; 2]>::try_from(e).ok())
        });
        let at = table
            .and_then(|t| t.series.get(&code))
            .and_then(|e| e.sizes.get(&size));
        let missing: Vec<String> = Component::needs(fam, ends)
            .into_iter()
            .filter(|k| {
                v["dimensions"].get(*k).is_none()
                    && !at.is_some_and(|z| z.dimensions.contains_key(*k))
            })
            .map(str::to_owned)
            .collect();
        v["in_components_json"] = json!(at.is_some());
        if !missing.is_empty() {
            v["entry"] = skeleton(&code, fam.name, &size, &missing);
            v["file"] = json!(COMPONENTS);
        }
        v["missing"] = json!(missing);
    }
    let w = warnings_for(
        conn,
        &[(code.clone(), s.as_ref().map(|s| s.fetched_at))],
        now,
        max_age,
    );
    if !w.is_empty() {
        v["warnings"] = json!(w);
    }
    Ok(v)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::components::{jlcmc, sync};
    use ryu_session::job::Job;
    use std::time::Duration;

    pub(crate) const NOW: u64 = 1_765_000_000;

    /// A cache synced from the fixture site at `NOW`: EDLA, HGYG and TPAA.
    pub(crate) fn synced_root() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let job = Job::default();
        let pace = sync::Pace::new(Duration::ZERO, &job, NOW);
        sync::sync_with(
            &jlcmc::fixture_fake("http://t"),
            "http://t",
            dir.path(),
            &jlcmc::CONNECTOR,
            &[],
            &pace,
        )
        .unwrap();
        dir
    }

    #[test]
    fn sources_say_what_is_synced_and_what_is_missing_or_old() {
        let empty = tempfile::tempdir().unwrap();
        let v = sources(empty.path(), NOW, 30 * DAY).unwrap();
        assert_eq!(v["sources"][0]["source"], "jlcmc");
        assert_eq!(v["sources"][0]["supplier"], "JLCMC");
        assert_eq!(v["sources"][0]["index"], Value::Null);
        assert_eq!(v["warnings"][0]["code"], "components_cache_stale");
        assert_eq!(v["warnings"][0]["reason"], "missing");
        assert_eq!(v["warnings"][0]["command"], "ryucad components sync");
        let dir = synced_root();
        let v = sources(dir.path(), NOW + DAY, 30 * DAY).unwrap();
        let s = &v["sources"][0];
        assert_eq!(s["index"]["listed"], 6);
        let codes: Vec<&str> = s["synced"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["series"].as_str().unwrap())
            .collect();
        assert_eq!(codes, ["EDLA", "EMLA", "EPDA", "HGYG", "TPAA"]);
        assert_eq!(s["synced"][0]["models"], 4);
        assert_eq!(s["synced"][0]["age_days"], 1);
        assert_eq!(s["synced"][0]["fetched_at"], "2025-12-06T05:46:40Z");
        // The fixture site lists no EDLG, EDLJ or EMJM: never synced here.
        assert_eq!(v["warnings"][0]["series"], json!(["EDLG", "EDLJ", "EMJM"]));
        assert_eq!(v["warnings"].as_array().unwrap().len(), 1);
        // Older than max_age: stale, with its age and the sync to run.
        let v = sources(dir.path(), NOW + 40 * DAY, 30 * DAY).unwrap();
        let w = v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["reason"] == "stale")
            .unwrap();
        assert_eq!(w["age_days"], 40);
        assert_eq!(w["series"], json!(["EDLA", "EMLA", "EPDA", "HGYG", "TPAA"]));
        assert_eq!(w["command"], "ryucad components sync");
        // A series synced by name that no decoder reads is named in its sync.
        let x = warnings_for(&jlcmc::CONNECTOR, &[("DSBA".into(), None)], NOW, 30 * DAY);
        assert_eq!(x[0]["command"], "ryucad components sync --series DSBA");
    }

    fn q(conds: &[&str]) -> Query {
        Query {
            conditions: conds.iter().map(|s| s.to_string()).collect(),
            ..Query::default()
        }
    }

    #[test]
    fn search_finds_models_by_family_and_conditions_with_their_prices() {
        let dir = synced_root();
        let root = dir.path();
        let mounts = Query {
            family: Some("rubber_mount".into()),
            ..Query::default()
        };
        let v = search(root, &mounts, NOW, 30 * DAY).unwrap();
        assert_eq!(v["total"], 2);
        let h = &v["hits"][0];
        assert_eq!(h["mpn"], "HGYG-Z-2015-M6-L18");
        assert_eq!(h["supplier"], "JLCMC");
        assert_eq!(
            h["price"],
            json!({"currency": "USD", "breaks": [{"quantity": 1, "unit": "0.3122"}]})
        );
        assert_eq!(h["dimensions"]["stud_length"], "18 mm");
        assert_eq!(h["ends"], json!(["stud", "bore"]));
        assert_eq!(h["fetched_at"], "2025-12-06T05:46:40Z");
        // Lengths compare as lengths, the thread by its size, in page order.
        let v = search(root, &q(&["thread=M3", "length>=8mm"]), NOW, 30 * DAY).unwrap();
        let mpns: Vec<&str> = v["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["mpn"].as_str().unwrap())
            .collect();
        assert_eq!(mpns, ["EDLA-S1-M3-L8", "EDLA-S1-M3-L10", "EDLA-J2-M3-L8"]);
        assert_eq!(
            search(root, &q(&["length>8"]), NOW, 30 * DAY).unwrap()["hits"][0]["mpn"],
            "EDLA-S1-M3-L10"
        );
        assert_eq!(
            search(root, &q(&["length=0.01m"]), NOW, 30 * DAY).unwrap()["total"],
            1
        );
        // The page's own parameters and attributes, as text, case aside.
        assert_eq!(
            search(root, &q(&["Rubber Hardness=shore a60"]), NOW, 30 * DAY).unwrap()["total"],
            2
        );
        assert_eq!(
            search(root, &q(&["Groove Width Series=6"]), NOW, 30 * DAY).unwrap()["total"],
            2
        );
        // A limit keeps the total; series never synced here are warned of.
        let v = search(
            root,
            &Query {
                limit: Some(1),
                ..q(&["series=EDLA"])
            },
            NOW,
            30 * DAY,
        )
        .unwrap();
        assert_eq!(
            (v["total"].as_u64(), v["hits"].as_array().unwrap().len()),
            (Some(4), 1)
        );
        assert_eq!(v["warnings"][0]["reason"], "missing");
        // Nothing is guessed.
        for bad in ["length", "=8", "thread>M3"] {
            let e = search(root, &q(&[bad]), NOW, 30 * DAY).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{bad}");
            assert_eq!(e.details["param"], "conditions");
        }
        let acme = Query {
            supplier: Some("Acme".into()),
            ..Query::default()
        };
        assert_eq!(
            search(root, &acme, NOW, 30 * DAY).unwrap_err().details["param"],
            "supplier"
        );
        let rivet = Query {
            family: Some("rivet".into()),
            ..Query::default()
        };
        assert_eq!(
            search(root, &rivet, NOW, 30 * DAY).unwrap_err().details["param"],
            "family"
        );
    }

    #[test]
    fn show_gives_a_model_with_what_components_json_still_needs() {
        let dir = synced_root();
        let root = dir.path();
        let v = show(root, "HGYG-Z-2015-M6-L18", None, NOW, 30 * DAY).unwrap();
        assert_eq!(v["family"], "rubber_mount");
        assert_eq!(v["price"]["breaks"][0]["unit"], "0.3122");
        assert_eq!(v["missing"], json!(["bore_depth"]));
        assert_eq!(
            v["entry"]["series"]["HGYG"]["sizes"]["2015-M6"]["bore_depth"],
            Value::Null
        );
        assert_eq!(v["in_components_json"], false);
        assert!(v["datasheet"].as_str().unwrap().contains("serialCode=HGYG"));
        // A screw's length is in its number; its head is components.json's.
        let v = show(root, "EDLA-S1-M3-L8", None, NOW, 30 * DAY).unwrap();
        assert_eq!(
            v["missing"],
            json!([
                "head_diameter",
                "head_height",
                "socket_across_flats",
                "socket_depth"
            ])
        );
        let t =
            crate::doc::components::from_json(&json!({"format": 1, "kind": "ryucad.components",
            "series": {"EDLA": {"family": "socket_head_screw", "sizes": {"M3": {
                "head_diameter": "5.5 mm", "head_height": "3 mm",
                "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}}}}))
            .unwrap();
        let v = show(root, "EDLA-S1-M3-L8", Some(&t), NOW, 30 * DAY).unwrap();
        assert_eq!(v["missing"], json!([]));
        assert_eq!(v["in_components_json"], true);
        assert!(v.get("entry").is_none());
        // Decoded but not synced: what the number says, and a warning.
        let v = show(root, "EDLG-S1-M6-L8", None, NOW, 30 * DAY).unwrap();
        assert_eq!(v["family"], "button_head_screw");
        assert!(v.get("price").is_none());
        assert_eq!(v["warnings"][0]["reason"], "missing");
        // Synced but not listed; neither decoded nor synced.
        assert_eq!(
            show(root, "EDLA-S1-M3-L99", None, NOW, 30 * DAY)
                .unwrap_err()
                .code,
            Code::NotFound
        );
        let e = show(root, "DSBA-12-50", None, NOW, 30 * DAY).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        assert!(
            e.message.contains("components sync --series"),
            "{}",
            e.message
        );
    }
}
