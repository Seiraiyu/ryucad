//! `components sync` (ryucad 46.E, design 1404, question 1967). It is
//! the only thing that reaches a catalogue's site, and only when asked:
//! - one request at a time, with [`PAUSE`] between;
//! - ryucad's own User-Agent;
//! - a cancel heard between requests and within the pause.
//!
//! It writes the index first, then each series whole, so a sync that
//! fails or is stopped leaves every file either as it was or new.

use super::cache;
use super::{CONNECTORS, Connector};
use crate::error::{Code, Error, Result};
use ryu_session::job::{Job, Phase};
use ryueda_parts::fetch::Fetch;
use ryueda_parts::source::Call;
use serde_json::{Value, json};
use std::cell::Cell;
use std::path::Path;
use std::time::{Duration, Instant};

/// The pause between two requests to a site.
pub const PAUSE: Duration = Duration::from_secs(1);

/// How a sync goes: its pause, its job (cancel and progress), and the
/// time it records.
pub struct Pace<'a> {
    pub pause: Duration,
    pub job: &'a Job,
    /// UTC seconds, written as each file's `fetched_at`.
    pub now: u64,
    asked: Cell<bool>,
}

impl<'a> Pace<'a> {
    pub fn new(pause: Duration, job: &'a Job, now: u64) -> Pace<'a> {
        Pace {
            pause,
            job,
            now,
            asked: Cell::new(false),
        }
    }

    /// What a fetch is given: the job's cancel.
    pub fn call(&self) -> Call<'_> {
        Call {
            cancel: self.job.kernel_cancel(),
            deadline: None,
        }
    }

    /// Before each request: the pause (but not before the first one),
    /// listening for a cancel.
    pub fn wait(&self) -> Result<()> {
        self.job.check()?;
        if self.asked.replace(true) {
            let end = Instant::now() + self.pause;
            loop {
                let now = Instant::now();
                if now >= end {
                    break;
                }
                std::thread::sleep((end - now).min(Duration::from_millis(50)));
                self.job.check()?;
            }
        }
        Ok(())
    }
}

/// UTC seconds now, or `RYUCAD_NOW` (the CLI's tests fix it, so a sync
/// in process and one through the daemon record the same time).
pub fn now() -> u64 {
    if let Some(t) = std::env::var(crate::annotation::NOW_VAR)
        .ok()
        .and_then(|t| ryueda_parts::time::parse_rfc3339(&t))
    {
        return t;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `conn`'s index and the series asked for (by default those it decodes)
/// fetched from `base` into `root`.
pub fn sync_with(
    fetch: &dyn Fetch,
    base: &str,
    root: &Path,
    conn: &Connector,
    asked: &[String],
    pace: &Pace,
) -> Result<Value> {
    let index = (conn.index)(fetch, base, pace)?;
    cache::write_index(root, &index)?;
    let wanted: Vec<String> = if asked.is_empty() {
        conn.decoded
            .iter()
            .filter(|s| index.series.contains_key(**s))
            .map(|s| s.to_string())
            .collect()
    } else {
        for s in asked {
            if !index.series.contains_key(s) {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "{} lists no series {s}: ryucad components search names those synced",
                        conn.supplier
                    ),
                )
                .with("param", "series")
                .with("value", s)
                .with("reason", "unknown_series"));
            }
        }
        asked.to_vec()
    };
    let stage = pace.job.begin(Phase::Fetch, "series", wanted.len());
    let mut synced = Vec::new();
    for code in &wanted {
        stage.step(|| code.clone())?;
        let s = (conn.series)(fetch, base, pace, code, &index.series[code])?;
        cache::write_series(root, &s)?;
        synced.push(json!({"series": s.series, "title": s.title, "models": s.models.len()}));
    }
    Ok(json!({
        "source": conn.name,
        "fetched_at": ryueda_parts::time::rfc3339(index.fetched_at),
        "listed": index.series.len(),
        "synced": synced,
    }))
}

/// `components sync`: JLCMC (the one source so far), from its site or
/// `from` (a mirror, or the tests' fixture site), into `root`.
pub fn sync(root: &Path, asked: &[String], from: Option<&str>, job: &Job) -> Result<Value> {
    let conn = &CONNECTORS[0];
    let base = from.unwrap_or(conn.site).trim_end_matches('/');
    if !(base.starts_with("https://") || base.starts_with("http://")) || base.len() < 9 {
        return Err(
            Error::new(Code::InvalidParam, "--from is an http or https address")
                .with("param", "from")
                .with("value", from.unwrap_or_default()),
        );
    }
    let pace = Pace::new(PAUSE, job, now());
    sync_with(&super::net::Https::new(), base, root, conn, asked, &pace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{cache, jlcmc};
    use ryu_session::job::Job;

    const BASE: &str = "http://site.test";

    fn run(fetch: &dyn Fetch, root: &Path, asked: &[&str], job: &Job) -> Result<Value> {
        let asked: Vec<String> = asked.iter().map(|s| s.to_string()).collect();
        let pace = Pace::new(Duration::ZERO, job, 1_765_000_000);
        sync_with(fetch, BASE, root, &jlcmc::CONNECTOR, &asked, &pace)
    }

    #[test]
    fn a_plain_sync_reads_the_index_then_each_decoded_series_one_request_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let site = jlcmc::fixture_fake(BASE);
        let v = run(&site, dir.path(), &[], &Job::default()).unwrap();
        assert_eq!(v["source"], "jlcmc");
        assert_eq!(v["listed"], 6);
        assert_eq!(v["fetched_at"], "2025-12-06T05:46:40Z");
        let synced: Vec<&str> = v["synced"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["series"].as_str().unwrap())
            .collect();
        // Decoded and listed, in the connector's order; DSBA isn't decoded.
        assert_eq!(synced, ["EDLA", "TPAA", "HGYG", "EMLA", "EPDA"]);
        assert_eq!(v["synced"][0]["models"], 4);
        let calls = site.calls();
        assert_eq!(calls[0], "http://site.test/sitemap-index.xml");
        assert_eq!(calls[1], "http://site.test/products/sitemap1.xml");
        assert!(
            calls[2].starts_with("http://site.test/product/s/E02/EDLA/"),
            "{calls:?}"
        );
        assert_eq!(calls[3], format!("{BASE}{}", jlcmc::PAGES));
        assert_eq!(calls.len(), 8, "{calls:?}");
        // The page request is the site's own.
        let sent = site.sent();
        let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
        assert_eq!(
            (body["serialCode"].as_str(), body["pageNum"].as_u64()),
            (Some("EDLA"), Some(2))
        );
        assert_eq!(
            sent[0].header_value("content-type"),
            Some("application/json")
        );
        // The cache holds the index and each series whole; the series keeps
        // the site's own URL, not the base it was read from.
        let root = dir.path();
        assert_eq!(
            cache::synced(root, "jlcmc").unwrap(),
            ["EDLA", "EMLA", "EPDA", "HGYG", "TPAA"]
        );
        let edla = cache::read_series(root, "jlcmc", "EDLA").unwrap().unwrap();
        assert_eq!(edla.models.len(), 4);
        assert!(
            edla.url
                .starts_with("https://jlcmc.com/product/s/E02/EDLA/"),
            "{}",
            edla.url
        );
        assert_eq!(edla.currency, "USD");
        assert_eq!(edla.fetched_at, 1_765_000_000);
        assert_eq!(
            cache::read_index(root, "jlcmc")
                .unwrap()
                .unwrap()
                .series
                .len(),
            6
        );
    }

    #[test]
    fn a_named_series_is_fetched_decoded_or_not_and_an_unknown_one_fetches_no_page() {
        let dir = tempfile::tempdir().unwrap();
        let site = jlcmc::fixture_fake(BASE);
        let v = run(&site, dir.path(), &["HGYG"], &Job::default()).unwrap();
        assert_eq!(v["synced"].as_array().unwrap().len(), 1);
        assert_eq!(site.calls().len(), 3);
        let e = run(&site, dir.path(), &["NOPE"], &Job::default()).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["reason"], "unknown_series");
        assert_eq!(e.details["value"], "NOPE");
        assert_eq!(site.calls().len(), 5, "only the two sitemaps again");
        // DSBA is listed but its page isn't there: unreachable, with the status.
        let e = run(&site, dir.path(), &["DSBA"], &Job::default()).unwrap_err();
        assert_eq!(e.code, Code::ComponentsSourceUnreachable);
        assert_eq!(e.details["status"], 404);
        assert!(e.details["url"].as_str().unwrap().contains("/DSBA/"));
        assert!(
            cache::read_series(dir.path(), "jlcmc", "DSBA")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_page_that_changed_shape_keeps_what_the_cache_had() {
        let dir = tempfile::tempdir().unwrap();
        run(
            &jlcmc::fixture_fake(BASE),
            dir.path(),
            &["HGYG"],
            &Job::default(),
        )
        .unwrap();
        let before = std::fs::read(dir.path().join("jlcmc/HGYG.json")).unwrap();
        let mut changed = jlcmc::fixture_fake(BASE);
        for (_, path, _) in jlcmc::fixture_site() {
            if path.contains("/HGYG/") {
                changed.put(
                    &format!("{BASE}{path}"),
                    include_bytes!("../../tests/data/jlcmc/changed.html").to_vec(),
                );
            }
        }
        let e = run(&changed, dir.path(), &["HGYG"], &Job::default()).unwrap_err();
        assert_eq!(e.code, Code::ComponentsSourceRefused);
        assert_eq!(e.details["reason"], "shape");
        assert_eq!(
            std::fs::read(dir.path().join("jlcmc/HGYG.json")).unwrap(),
            before
        );
    }

    #[test]
    fn a_cancelled_sync_stops_at_a_request_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let site = jlcmc::fixture_fake(BASE);
        let e = run(&site, dir.path(), &[], &Job::cancelled_at(3)).unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        assert!(site.calls().len() < 6, "{:?}", site.calls());
    }

    #[test]
    fn a_base_is_an_http_address() {
        let job = Job::default();
        for bad in ["ftp://x", "jlcmc.com", ""] {
            let e = sync(Path::new("/nonexistent"), &[], Some(bad), &job).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{bad}");
            assert_eq!(e.details["param"], "from");
        }
    }
}
