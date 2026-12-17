//! What the machine's catalogue cache answers (ryucad 46.E): `components
//! sources`, `search` and `show`. They read only the cache, never the
//! network. A series asked of it that was never synced here, or that is
//! older than `components.max_age`, is a `components_cache_stale`
//! warning that names the sync to run.

#[allow(unused_imports)]
use super::cache::{self, Model, Series};
#[allow(unused_imports)]
use super::{CONNECTORS, Connector, by_supplier, decode};
#[allow(unused_imports)]
use crate::doc::component::{Component, End};
#[allow(unused_imports)]
use crate::doc::components::{COMPONENTS, Components, skeleton};
#[allow(unused_imports)]
use crate::error::{Code, Error, Result};
#[allow(unused_imports)]
use crate::units::{Quantity, Unit};
#[allow(unused_imports)]
use ryueda_parts::time::rfc3339;
#[allow(unused_imports)]
use serde_json::{Value, json};
#[allow(unused_imports)]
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

#[cfg(test)]
mod tests {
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
        assert_eq!(s["index"]["listed"], 4);
        let codes: Vec<&str> = s["synced"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["series"].as_str().unwrap())
            .collect();
        assert_eq!(codes, ["EDLA", "HGYG", "TPAA"]);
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
        assert_eq!(w["series"], json!(["EDLA", "HGYG", "TPAA"]));
        assert_eq!(w["command"], "ryucad components sync");
        // A series synced by name that no decoder reads is named in its sync.
        let x = warnings_for(&jlcmc::CONNECTOR, &[("DSBA".into(), None)], NOW, 30 * DAY);
        assert_eq!(x[0]["command"], "ryucad components sync --series DSBA");
    }
}
