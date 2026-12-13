//! Channel networks kept (ryueda 12.D), as testbench runs are (12.C's
//! `sim::cache`): by the session, most recently used first, and on disk
//! under ryueda's cache folder, `si/v1/<key>.json`, trimmed with the
//! testbenches' rule. A key is BLAKE3 over every input: the engine
//! ([`ENGINE`], this build), the band, and every element's numbers and
//! the Touchstone files' BLAKE3s ([`super::build::Built::key_text`]).
//! An entry holds the network as Touchstone 2.0 text, which reads back
//! bit for bit, with its text's BLAKE3; one that doesn't read is a miss.

use crate::error::Result;
use crate::sim::cache::{Cached, Disk, MAX_BYTES};
use ryu_si::Network;
use ryu_si::touchstone::{Version, read, write};
use serde_json::{Value, json};
use std::sync::Arc;

pub const LAYOUT: &str = "si/v1";
pub const KIND: &str = "ryueda.si-run";
pub const FORMAT: u64 = 1;
/// The engine's version, part of every key: moved whenever `ryu-si`
/// answers differently for the same elements, as its goldens do.
pub const ENGINE: &str = "ryu-si.1";
/// How many networks a session keeps.
pub const SESSION: usize = 16;

pub type Memo = Vec<(String, Arc<Network>)>;

pub fn key(built: &str, to_hz: f64, points: usize) -> String {
    let mut h = blake3::Hasher::new();
    for b in [
        b"ryueda.si.1".as_slice(),
        ENGINE.as_bytes(),
        env!("CARGO_PKG_VERSION").as_bytes(),
        env!("RYUEDA_COMMIT").as_bytes(),
        &to_hz.to_bits().to_le_bytes(),
        &(points as u64).to_le_bytes(),
        built.as_bytes(),
    ] {
        h.update(&(b.len() as u64).to_le_bytes());
        h.update(b);
    }
    h.finalize().to_hex().to_string()
}

/// The disk cache; none in unit tests (as testbenches').
pub fn disk() -> Option<Disk> {
    if cfg!(test) {
        return None;
    }
    ryueda_parts::cache::ryueda_dir()
        .ok()
        .map(|d| Disk::at(d.join(LAYOUT)))
}

pub fn encode(key: &str, n: &Network) -> Option<String> {
    let text = write(n, Version::V2, &[]).ok()?;
    let check = blake3::hash(text.as_bytes()).to_hex().to_string();
    let v = json!({"kind": KIND, "format": FORMAT, "key": key, "blake3": check,
                   "ports": n.ports(), "touchstone": text});
    Some(serde_json::to_string(&v).expect("JSON values serialize") + "\n")
}

pub fn decode(key: &str, bytes: &[u8]) -> Option<Network> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    if v["kind"] != KIND || v["format"] != FORMAT || v["key"] != key {
        return None;
    }
    let text = v["touchstone"].as_str()?;
    if v["blake3"].as_str()? != blake3::hash(text.as_bytes()).to_hex().as_str() {
        return None;
    }
    let ports = v["ports"].as_u64()? as usize;
    read(text, Some(ports)).ok().map(|r| r.network)
}

/// The network kept under `key` in `memo` or on `disk`, else `run`'s,
/// kept in both.
pub fn cached(
    memo: &mut Memo,
    disk: Option<&Disk>,
    key: &str,
    run: impl FnOnce() -> Result<Network>,
) -> Result<(Arc<Network>, Option<Cached>)> {
    if let Some(i) = memo.iter().position(|(k, _)| k == key) {
        let hit = memo.remove(i);
        let n = hit.1.clone();
        memo.insert(0, hit);
        return Ok((n, Some(Cached::Session)));
    }
    let on_disk = disk.and_then(|d| {
        let path = d.path(key);
        let bytes = std::fs::read(&path).ok()?;
        match decode(key, &bytes) {
            Some(n) => {
                crate::sim::cache::touch(&path);
                Some(n)
            }
            None => {
                let _ = std::fs::remove_file(&path);
                None
            }
        }
    });
    let (n, from) = match on_disk {
        Some(n) => (Arc::new(n), Some(Cached::Disk)),
        None => {
            let n = Arc::new(run()?);
            if let (Some(d), Some(text)) = (disk, encode(key, &n)) {
                // A cache that can't be written is a cache missed.
                if crate::source::write_atomic(&d.path(key), text).is_ok() {
                    let _ = d.trim(MAX_BYTES, key);
                }
            }
            (n, None)
        }
    };
    memo.insert(0, (key.to_owned(), n.clone()));
    memo.truncate(SESSION);
    Ok((n, from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_si::{C64, Mat};

    fn net() -> Network {
        let m = Mat::from_rows(&[
            vec![C64::new(0.1, -0.2), C64::new(0.9, 0.1)],
            vec![C64::new(0.9, 0.1), C64::new(-0.0, 0.25)],
        ]);
        Network::new(vec![0.0, 1e9], vec![45.0, 45.0], vec![m.clone(), m]).unwrap()
    }

    #[test]
    fn an_entry_reads_back_bit_for_bit_and_only_under_its_key() {
        let text = encode("k", &net()).unwrap();
        assert_eq!(decode("k", text.as_bytes()), Some(net()));
        assert_eq!(decode("j", text.as_bytes()), None);
        let bad = text.replace("9e-1", "8e-1");
        assert_eq!(decode("k", bad.as_bytes()), None);
    }

    #[test]
    fn the_session_keeps_what_ran_and_a_disk_entry_answers_another() {
        let dir = tempfile::tempdir().unwrap();
        let d = Disk::at(dir.path());
        let mut memo = Memo::new();
        let (_, from) = cached(&mut memo, Some(&d), "k", || Ok(net())).unwrap();
        assert_eq!(from, None);
        let (_, from) = cached(&mut memo, Some(&d), "k", || panic!("kept")).unwrap();
        assert_eq!(from, Some(Cached::Session));
        let mut fresh = Memo::new();
        let (n, from) = cached(&mut fresh, Some(&d), "k", || panic!("on disk")).unwrap();
        assert_eq!((from, &*n), (Some(Cached::Disk), &net()));
        assert_ne!(key("a", 1e9, 11), key("a", 1e9, 12));
    }
}
