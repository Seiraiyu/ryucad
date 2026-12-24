//! Testbench runs kept (design 1144, 12.C), so a run whose inputs
//! haven't moved is answered without the engine: by the session, most
//! recently used first, and on disk under ryueda's cache folder
//! (`RYUEDA_CACHE_DIR`, else the OS's), `sims/v1/<key>.json`, kept to
//! [`MAX_BYTES`] by dropping the least recently used.
//!
//! A run's key ([`key`]) is BLAKE3 over every input that reaches it: the
//! testbench's file, the circuit's text and each file it includes (by
//! name, path and BLAKE3), the engine ([`ENGINE`] and this build's
//! version and commit) and the caps the run is held to. What a request
//! asks of the answer (`brief`, `files`) isn't an input: an answer is
//! shaped from the whole run, and measures, findings and waivers are
//! worked out again from it each time, so an `erc.json` edit never needs
//! a run.
//!
//! What is kept is the engine's result ([`Ran`]): each analysis's
//! waveforms, the run's warnings, and the engine's refusal when it
//! refused (`sim_failed`), which is as deterministic as a result. A
//! cancelled run, and a testbench that makes no circuit, keep nothing.
//!
//! An entry is compact JSON (not canonical: `-0` keeps its sign), its numbers in the shortest
//! form that reads back to the same bits, with the BLAKE3 of its run's
//! text: an entry that doesn't read, names another key or fails its hash
//! is a miss, removed, and written again by the run that follows.

use super::circuit::Built;
use super::run::{Failure, Ran};
use crate::error::{Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use ryu_spice::analysis::{RunLog, Waveforms};
use ryu_spice::core::{C64, Limits};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The disk cache's folder below ryueda's cache folder.
pub const LAYOUT: &str = "sims/v1";
/// An entry's kind and format.
pub const KIND: &str = "ryueda.sim-run";
pub const FORMAT: u64 = 1;
/// The engine's results' version, part of every key: moved whenever
/// `ryu-spice` answers differently for the same text, as its goldens do.
pub const ENGINE: &str = "ryu-spice.1";
/// The disk cache's size: trimmed to nine tenths of it, least recently
/// used first, after a write that passes it.
pub const MAX_BYTES: u64 = 256 << 20;
/// How many runs a session keeps, most recently used first.
pub const SESSION: usize = 16;

/// A session's runs by key, most recently used first.
pub type Memo = Vec<(String, Arc<Ran>)>;

/// Where a run's answer came from, when not from the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cached {
    Session,
    Disk,
}

/// A run's key: BLAKE3, in hex, over `bench` (the testbench's canonical
/// text, its file's bytes), the circuit `built` and what it includes,
/// the engine and this build, and `limits`, each a length-prefixed piece;
/// and the automatic stop's rule when the bench has one (`auto`, 22.E).
pub fn key(bench: &str, built: &Built, limits: &Limits, auto: bool) -> String {
    let mut h = blake3::Hasher::new();
    let mut piece = |b: &[u8]| {
        h.update(&(b.len() as u64).to_le_bytes());
        h.update(b);
    };
    piece(b"ryueda.sim.1");
    piece(ENGINE.as_bytes());
    piece(env!("CARGO_PKG_VERSION").as_bytes());
    piece(env!("RYUEDA_COMMIT").as_bytes());
    piece(bench.as_bytes());
    piece(built.text().as_bytes());
    for (name, f) in &built.includes {
        piece(name.as_bytes());
        piece(f.path.as_bytes());
        piece(f.blake3.as_bytes());
    }
    for n in [
        limits.time_points,
        limits.freq_points,
        limits.sweep_points,
        limits.elements,
    ] {
        piece(&n.to_le_bytes());
    }
    // The automatic stop's rule, by version: 2 waits for a delayed
    // stimulus (PR #1965's review), so 1's early stops aren't answered.
    if auto {
        piece(b"settle.2");
    }
    h.finalize().to_hex().to_string()
}

/// The disk cache: entries in one folder, by key.
#[derive(Clone, Debug)]
pub struct Disk {
    dir: PathBuf,
}

impl Disk {
    /// The disk cache under ryueda's cache folder; none when no folder
    /// can be found (no `HOME`), and runs then go uncached on disk. None
    /// in this crate's unit tests, which write nothing outside their own
    /// folders (the integration tests set `RYUEDA_CACHE_DIR`).
    pub fn open() -> Option<Disk> {
        if cfg!(test) {
            return None;
        }
        ryueda_parts::cache::ryueda_dir()
            .ok()
            .map(|d| Disk::at(d.join(LAYOUT)))
    }

    /// The disk cache in `dir`.
    pub fn at(dir: impl Into<PathBuf>) -> Disk {
        Disk { dir: dir.into() }
    }

    /// Where `key`'s entry is.
    pub fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    /// The run kept under `key`, its entry marked used; none when there
    /// is none, or it doesn't read (removed then).
    pub fn read(&self, key: &str) -> Option<Ran> {
        let path = self.path(key);
        let bytes = std::fs::read(&path).ok()?;
        match decode(key, &bytes) {
            Some(r) => {
                touch(&path);
                Some(r)
            }
            None => {
                let _ = std::fs::remove_file(&path);
                None
            }
        }
    }

    /// Keeps `ran` under `key`, then trims the cache to `max` bytes. A run
    /// with a value JSON can't hold (not finite) isn't kept.
    pub fn write(&self, key: &str, ran: &Ran, max: u64) -> Result<()> {
        let Some(text) = encode(key, ran) else {
            return Ok(());
        };
        crate::source::write_atomic(&self.path(key), text)?;
        self.trim(max, key)
    }

    /// Drops the least recently used entries, `keep` last, until the
    /// cache holds nine tenths of `max` bytes, when it holds more than
    /// `max`.
    pub fn trim(&self, max: u64, keep: &str) -> Result<()> {
        let Ok(list) = std::fs::read_dir(&self.dir) else {
            return Ok(());
        };
        let mut entries: Vec<(std::time::SystemTime, bool, PathBuf, u64)> = Vec::new();
        for e in list.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if crate::source::is_temporary(&name) || !name.ends_with(".json") {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            let used = m.modified().unwrap_or(std::time::UNIX_EPOCH);
            let kept = name.strip_suffix(".json") == Some(keep);
            entries.push((used, kept, e.path(), m.len()));
        }
        let mut total: u64 = entries.iter().map(|e| e.3).sum();
        if total <= max {
            return Ok(());
        }
        entries.sort_by(|a, b| (a.1, a.0, &a.2).cmp(&(b.1, b.0, &b.2)));
        let goal = max / 10 * 9;
        for (_, _, path, len) in entries {
            if total <= goal {
                break;
            }
            std::fs::remove_file(&path).map_err(|e| Error::io(&path, &e))?;
            total -= len;
        }
        Ok(())
    }
}

/// Marks a file used now: the trim drops the least recently used.
pub(crate) fn touch(path: &Path) {
    if let Ok(f) = std::fs::File::options().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// The run kept under `key` in `memo` or on `disk`, else `run`'s, kept
/// in both when it ran: with where it came from. A run that fails (a
/// cancel) keeps nothing.
pub fn cached(
    memo: &mut Memo,
    disk: Option<&Disk>,
    key: &str,
    run: impl FnOnce() -> Result<Ran>,
) -> Result<(Arc<Ran>, Option<Cached>)> {
    if let Some(i) = memo.iter().position(|(k, _)| k == key) {
        let hit = memo.remove(i);
        let ran = hit.1.clone();
        memo.insert(0, hit);
        return Ok((ran, Some(Cached::Session)));
    }
    let (ran, from) = match disk.and_then(|d| d.read(key)) {
        Some(r) => (Arc::new(r), Some(Cached::Disk)),
        None => {
            let r = Arc::new(run()?);
            if let Some(d) = disk {
                // A cache that can't be written is a cache missed, never
                // the run's failure.
                let _ = d.write(key, &r, MAX_BYTES);
            }
            (r, None)
        }
    };
    memo.insert(0, (key.to_owned(), ran.clone()));
    memo.truncate(SESSION);
    Ok((ran, from))
}

/// The run `key` names when a cache holds it (the session's, then the
/// disk's), never running it (ryueda 22.F: what a review reads of the
/// benches it wasn't asked to run). A disk hit joins the session's.
pub fn peek(memo: &mut Memo, disk: Option<&Disk>, key: &str) -> Option<(Arc<Ran>, Cached)> {
    if let Some((_, r)) = memo.iter().find(|(k, _)| k == key) {
        return Some((r.clone(), Cached::Session));
    }
    let r = Arc::new(disk?.read(key)?);
    memo.insert(0, (key.to_owned(), r.clone()));
    memo.truncate(SESSION);
    Some((r, Cached::Disk))
}

/// Whether every number of `w` is finite, so JSON holds it.
fn finite(w: &Waveforms) -> bool {
    w.x.iter()
        .chain(w.real.iter().flat_map(|(_, v)| v))
        .all(|x| x.is_finite())
        && w.complex
            .iter()
            .flat_map(|(_, v)| v)
            .all(|c| c.re.is_finite() && c.im.is_finite())
}

/// `ran` as JSON.
fn ran_json(ran: &Ran) -> Value {
    let waves: Vec<Value> = ran
        .waves
        .iter()
        .map(|w| {
            json!({
                "analysis": w.analysis,
                "scale": w.scale,
                "x": w.x,
                "real": w.real,
                "complex": w.complex.iter().map(|(n, v)| {
                    (n, v.iter().map(|c| [c.re, c.im]).collect::<Vec<_>>())
                }).collect::<Vec<_>>(),
                "log": {
                    "iterations": w.log.iterations,
                    "continuations": w.log.continuations,
                    "accepted": w.log.accepted,
                    "rejected": w.log.rejected,
                },
            })
        })
        .collect();
    let warnings: Vec<Value> = ran
        .warnings
        .iter()
        .map(|f| json!({"severity": f.severity, "error": f.error}))
        .collect();
    let failed = ran
        .failed
        .as_ref()
        .map(|f| json!({"analysis": f.analysis, "error": f.error}));
    let mut out = json!({"waves": waves, "warnings": warnings, "failed": failed});
    // Only when a transient stopped itself (22.E), so other entries keep
    // their bytes.
    if ran.stops.iter().any(Option::is_some) {
        out["stops"] = json!(
            ran.stops
                .iter()
                .map(|s| s.map(|(t, ok)| json!([t, ok])))
                .collect::<Vec<_>>()
        );
    }
    out
}

/// An entry's text: `ran` and the BLAKE3 of its text, under `key`; none
/// for a run JSON can't hold.
pub fn encode(key: &str, ran: &Ran) -> Option<String> {
    if !ran.waves.iter().all(finite) {
        return None;
    }
    let body = ran_json(ran);
    let text = serde_json::to_string(&body).expect("JSON values serialize");
    let check = blake3::hash(text.as_bytes()).to_hex().to_string();
    let entry = json!({"kind": KIND, "format": FORMAT, "key": key, "blake3": check, "ran": body});
    Some(serde_json::to_string(&entry).expect("JSON values serialize") + "\n")
}

/// The run an entry's `bytes` hold, when they read as an entry for
/// `key` whose run's text has its hash.
pub fn decode(key: &str, bytes: &[u8]) -> Option<Ran> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    if v["kind"] != KIND || v["format"] != FORMAT || v["key"] != key {
        return None;
    }
    let body = &v["ran"];
    let text = serde_json::to_string(body).ok()?;
    if v["blake3"].as_str()? != blake3::hash(text.as_bytes()).to_hex().as_str() {
        return None;
    }
    let floats =
        |v: &Value| -> Option<Vec<f64>> { v.as_array()?.iter().map(Value::as_f64).collect() };
    let mut waves = Vec::new();
    for w in body["waves"].as_array()? {
        let analysis = match w["analysis"].as_str()? {
            "op" => "op",
            "dc" => "dc",
            "ac" => "ac",
            "tran" => "tran",
            _ => return None,
        };
        let mut real = Vec::new();
        for r in w["real"].as_array()? {
            real.push((r[0].as_str()?.to_owned(), floats(&r[1])?));
        }
        let mut complex = Vec::new();
        for c in w["complex"].as_array()? {
            let values: Option<Vec<C64>> = c[1]
                .as_array()?
                .iter()
                .map(|p| {
                    Some(C64 {
                        re: p[0].as_f64()?,
                        im: p[1].as_f64()?,
                    })
                })
                .collect();
            complex.push((c[0].as_str()?.to_owned(), values?));
        }
        let log = &w["log"];
        waves.push(Waveforms {
            analysis,
            scale: w["scale"].as_str()?.to_owned(),
            x: floats(&w["x"])?,
            real,
            complex,
            log: RunLog {
                iterations: log["iterations"].as_u64()?,
                continuations: serde_json::from_value(log["continuations"].clone()).ok()?,
                accepted: log["accepted"].as_u64()?,
                rejected: log["rejected"].as_u64()?,
            },
        });
    }
    let mut warnings = Vec::new();
    for f in body["warnings"].as_array()? {
        let severity = match f["severity"].as_str()? {
            "error" => Severity::Error,
            "warning" => Severity::Warning,
            _ => return None,
        };
        warnings.push(Fault {
            severity,
            error: serde_json::from_value(f["error"].clone()).ok()?,
        });
    }
    let failed = match &body["failed"] {
        Value::Null => None,
        f => Some(Failure {
            analysis: match &f["analysis"] {
                Value::Null => None,
                a => Some(Id::parse(a.as_str()?, "analysis").ok()?),
            },
            error: serde_json::from_value(f["error"].clone()).ok()?,
        }),
    };
    let stops = match &body["stops"] {
        Value::Null => vec![None; waves.len()],
        s => s
            .as_array()?
            .iter()
            .map(|x| match x {
                Value::Null => Some(None),
                x => Some(Some((x[0].as_f64()?, x[1].as_bool()?))),
            })
            .collect::<Option<Vec<_>>>()?,
    };
    Some(Ran {
        waves,
        warnings,
        failed,
        stops,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use crate::sim::run::{limits, simulate};
    use ryu_session::job::Job;

    fn rc() -> Built {
        Built::for_tests(
            "* rc\nv_in in 0 pulse(0 1 0 1e-9 1e-9 1 2) ac 1\nr_r1 in out 1000\nc_c1 out 0 1e-9\n\
             .op\n.ac dec 5 1 1e6\n.tran 1e-8 2e-6 0 1e-8\n.end\n",
            &["op", "ac", "tran"],
            &[("out", "v(out)")],
        )
    }

    fn ran() -> Ran {
        simulate(&rc(), "rc", limits(None), &Job::default()).unwrap()
    }

    #[test]
    fn an_entry_reads_back_to_the_same_bits() {
        let mut r = ran();
        r.waves[2].real[0].1[1] = -0.0;
        r.warnings
            .push(Fault::warning(Code::SimModelUnsupported, "kf").with("sim", "rc"));
        r.failed = Some(Failure {
            analysis: Some(Id::parse("tran", "t").unwrap()),
            error: Error::new(Code::SimCapExceeded, "cap").with("cap", "time_points"),
        });
        let text = encode("k", &r).unwrap();
        let back = decode("k", text.as_bytes()).unwrap();
        assert_eq!(back.waves, r.waves);
        assert!(back.waves[2].real[0].1[1].is_sign_negative());
        assert_eq!(back.warnings, r.warnings);
        assert_eq!(
            back.failed.as_ref().map(|f| (&f.analysis, &f.error)),
            r.failed.as_ref().map(|f| (&f.analysis, &f.error))
        );
        // Another key's, or a byte changed, is no entry.
        assert!(decode("other", text.as_bytes()).is_none());
        let flipped = text.replacen("1e-9", "2e-9", 1);
        if flipped != text {
            assert!(decode("k", flipped.as_bytes()).is_none());
        }
        assert!(decode("k", b"{").is_none());
    }

    #[test]
    fn a_run_is_kept_by_the_session_and_on_disk_and_a_cancel_keeps_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Disk::at(dir.path());
        let mut memo = Memo::new();
        let (first, from) = cached(&mut memo, Some(&disk), "a", || Ok(ran())).unwrap();
        assert_eq!(from, None);
        assert!(disk.path("a").is_file());
        // The session's: the engine isn't asked.
        let (again, from) = cached(&mut memo, Some(&disk), "a", || panic!("ran again")).unwrap();
        assert_eq!(from, Some(Cached::Session));
        assert!(Arc::ptr_eq(&first, &again));
        // Another session's: from disk, the same bits.
        let mut other = Memo::new();
        let (read, from) = cached(&mut other, Some(&disk), "a", || panic!("ran again")).unwrap();
        assert_eq!(from, Some(Cached::Disk));
        assert_eq!(read.waves, first.waves);
        // A cancelled run keeps nothing.
        let e = cached(&mut memo, Some(&disk), "b", || {
            Err(Error::new(Code::Cancelled, "cancelled"))
        })
        .unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        assert!(!disk.path("b").exists());
        assert_eq!(memo.len(), 1);
    }

    #[test]
    fn a_corrupt_entry_is_a_miss_and_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Disk::at(dir.path());
        disk.write("a", &ran(), MAX_BYTES).unwrap();
        let good = std::fs::read(disk.path("a")).unwrap();
        std::fs::write(disk.path("a"), &good[..good.len() / 2]).unwrap();
        assert!(disk.read("a").is_none());
        assert!(!disk.path("a").exists(), "removed");
        let mut memo = Memo::new();
        let (_, from) = cached(&mut memo, Some(&disk), "a", || Ok(ran())).unwrap();
        assert_eq!(from, None);
        assert_eq!(std::fs::read(disk.path("a")).unwrap(), good);
    }

    #[test]
    fn the_trim_drops_the_least_recently_used_first() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Disk::at(dir.path());
        let r = ran();
        let size = encode("a", &r).unwrap().len() as u64;
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for (k, ago) in [("a", 30), ("b", 10), ("c", 20)] {
            disk.write(k, &r, u64::MAX).unwrap();
            let f = std::fs::File::options()
                .write(true)
                .open(disk.path(k))
                .unwrap();
            f.set_modified(old - std::time::Duration::from_secs(ago))
                .unwrap();
        }
        // Read: used now, so kept.
        assert!(disk.read("a").is_some());
        // Four entries over a cap of three: down to 2.7, so the two least
        // recently used go (c, then b), the one just written kept.
        disk.write("d", &r, size * 3).unwrap();
        let left: Vec<bool> = ["a", "b", "c", "d"]
            .iter()
            .map(|k| disk.path(k).exists())
            .collect();
        assert_eq!(left, [true, false, false, true]);
    }

    #[test]
    fn a_key_moves_with_every_input_and_nothing_else() {
        let b = rc();
        let l = limits(None);
        let k = key("bench", &b, &l, false);
        assert_eq!(k, key("bench", &rc(), &l, false));
        assert_ne!(
            k,
            key("bench", &rc(), &l, true),
            "the automatic stop's rule"
        );
        assert_ne!(k, key("bench 2", &b, &l, false));
        let mut l2 = l;
        l2.time_points += 1;
        assert_ne!(k, key("bench", &b, &l2, false));
        let other = Built::for_tests(
            "* rc\nv_in in 0 pulse(0 1 0 1e-9 1e-9 1 2) ac 1\nr_r1 in out 2000\nc_c1 out 0 1e-9\n\
             .op\n.ac dec 5 1 1e6\n.tran 1e-8 2e-6 0 1e-8\n.end\n",
            &["op", "ac", "tran"],
            &[("out", "v(out)")],
        );
        assert_ne!(k, key("bench", &other, &l, false));
    }
}
