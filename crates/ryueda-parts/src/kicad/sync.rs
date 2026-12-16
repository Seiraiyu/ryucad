//! `parts sync kicad`: each pinned archive fetched, its SHA-256 checked,
//! the files a part is made from unpacked into `next/`, and `next/`
//! swapped in as `current/`, as the JLC index is. A sync stopped or
//! failed leaves the libraries there were.

use super::Pin;
use crate::catalogue::{Progress, Synced};
use crate::error::{Code, Error, Result};
use crate::fetch::Fetch;
use crate::source::Call;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const KIND: &str = "ryueda.kicad-libraries";
pub const FORMAT: u64 = 1;
/// At most this much unpacked from one archive.
const MAX_UNPACKED: u64 = 512 << 20;
/// At most this many entries in one archive.
const MAX_ENTRIES: u64 = 200_000;

/// Which files of an archive are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// `*.kicad_sym` at the top, into `symbols/`.
    Symbols,
    /// `<Lib>.pretty/*.kicad_mod`, into `footprints/`.
    Footprints,
}

/// What a synced folder says of itself.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Meta {
    pub kind: String,
    pub format: u64,
    pub version: String,
    pub fetched_at: u64,
    pub symbols: u64,
    pub footprints: u64,
}

pub fn read_meta(dir: &Path) -> Option<Meta> {
    let text = std::fs::read_to_string(dir.join("meta.json")).ok()?;
    let m: Meta = serde_json::from_str(&text).ok()?;
    (m.kind == KIND && m.format == FORMAT).then_some(m)
}

fn io(p: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error::io(p, &e)
}

fn refused(archive: &str, reason: &str, message: String) -> Error {
    Error::new(Code::PartsSourceRefused, message)
        .with("source", super::NAME)
        .with("archive", archive)
        .with("reason", reason)
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The connector's sync: [`sync_pinned`] with [`super::pins_here`].
pub fn sync(
    fetch: &dyn Fetch,
    base: &str,
    root: &Path,
    now: u64,
    call: &Call,
    progress: Progress,
) -> Result<Synced> {
    sync_pinned(fetch, base, root, now, call, progress, &super::pins_here())
}

/// Fetches each of `pins` from `base`, checks it and unpacks it into
/// `root/next`, writes the meta and swaps `next` in.
pub fn sync_pinned(
    fetch: &dyn Fetch,
    base: &str,
    root: &Path,
    now: u64,
    call: &Call,
    progress: Progress,
    pins: &[Pin],
) -> Result<Synced> {
    let next = root.join("next");
    if next.exists() {
        std::fs::remove_dir_all(&next).map_err(io(&next))?;
    }
    std::fs::create_dir_all(&next).map_err(io(&next))?;
    let (mut bytes, mut counts) = (0u64, [0u64; 2]);
    for (i, pin) in pins.iter().enumerate() {
        progress(i, pins.len(), &pin.archive)?;
        call.go_on()?;
        let url = format!("{base}/{}", pin.archive);
        let body = fetch.get(&url, call)?;
        bytes += body.len() as u64;
        let got = sha256(&body);
        if got != pin.sha256 {
            return Err(refused(
                &pin.archive,
                "sha256",
                format!("{url}: SHA-256 {got}, pinned {}", pin.sha256),
            ));
        }
        let into = next.join(match pin.wanted {
            Wanted::Symbols => "symbols",
            Wanted::Footprints => "footprints",
        });
        std::fs::create_dir_all(&into).map_err(io(&into))?;
        let n = unpack(&body, &pin.top, &into, pin.wanted)?;
        counts[(pin.wanted == Wanted::Footprints) as usize] += n;
    }
    let meta = Meta {
        kind: KIND.to_owned(),
        format: FORMAT,
        version: super::VERSION.to_owned(),
        fetched_at: now,
        symbols: counts[0],
        footprints: counts[1],
    };
    let text = serde_json::to_string(&meta).expect("a meta serializes");
    let at = next.join("meta.json");
    std::fs::write(&at, text).map_err(io(&at))?;
    swap(root)?;
    Ok(Synced {
        parts: 0,
        files: pins.len() as u64,
        bytes,
        skipped_rows: 0,
        created: super::VERSION.to_owned(),
        fetched_at: now,
    })
}

/// `current` to `old`, `next` to `current`, `old` removed.
fn swap(root: &Path) -> Result<()> {
    let (cur, next, old) = (root.join("current"), root.join("next"), root.join("old"));
    if old.exists() && cur.exists() {
        std::fs::remove_dir_all(&old).map_err(io(&old))?;
    }
    if cur.exists() {
        std::fs::rename(&cur, &old).map_err(io(&cur))?;
    }
    std::fs::rename(&next, &cur).map_err(io(&next))?;
    if old.exists() {
        std::fs::remove_dir_all(&old).map_err(io(&old))?;
    }
    Ok(())
}

/// The path under `top/` as relative parts, or `None` for one that leaves
/// it (absolute, a drive, `..`, another top).
fn inside(name: &str, top: &str) -> Option<Vec<String>> {
    let p = name.replace('\\', "/");
    if p.starts_with('/') || (p.len() >= 2 && p.as_bytes()[1] == b':') {
        return None;
    }
    let parts: Vec<&str> = p
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if parts.contains(&"..") || parts.first() != Some(&top) {
        return None;
    }
    Some(parts[1..].iter().map(|s| (*s).to_owned()).collect())
}

/// Unpacks the files `wanted` keeps from a gzipped tar into `into`; gives
/// how many (symbol libraries, or footprints).
pub fn unpack(tgz: &[u8], top: &str, into: &Path, wanted: Wanted) -> Result<u64> {
    let bad = |e: std::io::Error| refused(top, "archive", format!("{top}: {e}"));
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    let (mut n, mut entries, mut total) = (0u64, 0u64, 0u64);
    for entry in archive.entries().map_err(bad)? {
        let mut entry = entry.map_err(bad)?;
        entries += 1;
        if entries > MAX_ENTRIES {
            return Err(refused(
                top,
                "archive",
                format!("{top}: more than {MAX_ENTRIES} entries"),
            ));
        }
        if !entry.header().entry_type().is_file() {
            // Pax headers, folders and links: no file a part is made from.
            continue;
        }
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let Some(rel) = inside(&name, top) else {
            return Err(refused(
                top,
                "path",
                format!("{name}: a path outside {top}/"),
            ));
        };
        let keep = match (wanted, rel.as_slice()) {
            (Wanted::Symbols, [f]) => f.ends_with(".kicad_sym"),
            (Wanted::Footprints, [d, f]) => d.ends_with(".pretty") && f.ends_with(".kicad_mod"),
            _ => false,
        };
        if !keep {
            continue;
        }
        total += entry.size();
        if total > MAX_UNPACKED {
            return Err(refused(
                top,
                "archive",
                format!("{top}: more than {MAX_UNPACKED} bytes unpacked"),
            ));
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut data).map_err(bad)?;
        let path: PathBuf = rel.iter().fold(into.to_path_buf(), |p, s| p.join(s));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io(dir))?;
        }
        std::fs::write(&path, &data).map_err(io(&path))?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::{fetched_at, testing};

    fn run(fake: &crate::fetch::Fake, root: &Path, pins: &[Pin]) -> Result<Synced> {
        sync_pinned(
            fake,
            testing::BASE,
            root,
            7,
            &Call::default(),
            &mut |_, _, _| Ok(()),
            pins,
        )
    }

    #[test]
    fn a_sync_unpacks_the_pinned_archives_and_swaps_them_in() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, pins) = testing::site();
        let s = run(&fake, dir.path(), &pins).unwrap();
        assert_eq!((s.files, s.fetched_at), (2, 7));
        let cur = dir.path().join("current");
        assert!(cur.join("symbols/Ryu_Parts.kicad_sym").is_file());
        assert!(
            cur.join("footprints/Package_TO_SOT_SMD.pretty/SOT-23-5.kicad_mod")
                .is_file()
        );
        assert_eq!(fetched_at(dir.path()), Some(7));
        let m = read_meta(&cur).unwrap();
        assert_eq!(
            (m.version.as_str(), m.symbols, m.footprints),
            (super::super::VERSION, 1, 2)
        );
    }

    #[test]
    fn an_archive_whose_hash_differs_is_refused_and_the_old_one_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, pins) = testing::site();
        run(&fake, dir.path(), &pins).unwrap();
        let mut bad = pins.clone();
        bad[1].sha256 = "00".repeat(32);
        let e = run(&fake, dir.path(), &bad).unwrap_err();
        assert_eq!(e.code, Code::PartsSourceRefused);
        assert_eq!(e.details["reason"], "sha256");
        assert_eq!(fetched_at(dir.path()), Some(7));
    }

    #[test]
    fn paths_out_of_the_folder_are_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let tgz =
            testing::archive_with(&[("kicad-symbols-9.0.9/../evil.kicad_sym", b"x".as_slice())]);
        let e = unpack(
            &tgz,
            "kicad-symbols-9.0.9",
            &dir.path().join("symbols"),
            Wanted::Symbols,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::PartsSourceRefused);
        assert_eq!(e.details["reason"], "path");
        assert!(!dir.path().join("evil.kicad_sym").exists());
    }
}
