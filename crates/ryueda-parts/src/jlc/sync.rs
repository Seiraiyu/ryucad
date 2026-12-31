//! A sync: the manifest, the lookup table and every category's shards,
//! one file after another (each a step, where a cancel stops it), read
//! into records and written as `next/` and swapped in under the sync lock, so two syncs
//! at once leave one index whole. Anything that
//! fails leaves the index that was there.

use super::wire::{Lut, Manifest};
use crate::catalogue::{Progress, Synced};
use crate::error::Result;
use crate::fetch::Fetch;
use crate::source::Call;
use std::path::Path;

/// The catalogue at `base` through `fetch` into the index at `root` (the
/// parts cache's `jlc/`), as of `now`; `progress` is called before each
/// file.
pub fn sync(
    fetch: &dyn Fetch,
    base: &str,
    root: &Path,
    now: u64,
    call: &Call,
    progress: Progress,
) -> Result<Synced> {
    let get = |name: &str| {
        call.go_on()?;
        fetch
            .get(&format!("{base}/{name}"), call)
            .map_err(|e| e.with("file", name))
    };
    progress(0, 0, "manifest.json")?;
    let raw = get("manifest.json")?;
    let m = Manifest::read(&raw).map_err(|e| e.with("file", "manifest.json"))?;
    let files = 2 + m.shards().count();
    // The index's own steps count from the start (#1902).
    let total = files + super::index::STEPS;
    let mut bytes = raw.len() as u64;
    progress(1, total, &m.attributes_lut)?;
    let lut_raw = get(&m.attributes_lut)?;
    bytes += lut_raw.len() as u64;
    let lut = Lut::read(&lut_raw).map_err(|e| e.with("file", m.attributes_lut.as_str()))?;
    let mut records = Vec::new();
    let mut skipped = 0u64;
    for (i, (cat, shard)) in m.shards().enumerate() {
        progress(2 + i, total, shard)?;
        let body = get(shard)?;
        bytes += body.len() as u64;
        let rows = super::rows::read_shard(&body, &lut, cat).map_err(|e| e.with("file", shard))?;
        skipped += rows.skipped as u64;
        records.extend(rows.records);
    }
    call.go_on()?;
    let mut done = files;
    super::index::install(root, &records, now, &m.created, &mut |item| {
        done += 1;
        progress(done - 1, total, item)
    })?;
    // As the index counts them: a key the catalogue gives twice is kept once.
    let parts = super::index::read(root)?.map_or(0, |i| i.meta.parts);
    Ok(Synced {
        parts,
        files: files as u64,
        bytes,
        skipped_rows: skipped,
        created: m.created.clone(),
        fetched_at: now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{Code, Error};
    use crate::jlc::{index, testing};

    #[test]
    fn a_sync_builds_the_index_and_a_stopped_one_keeps_the_old() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jlc");
        let fake = testing::fake("2026-11-06T11:33:30+00:00");
        let mut steps = Vec::new();
        let out = sync(
            &fake,
            testing::BASE,
            &root,
            5_000,
            &Call::default(),
            &mut |done, total, item| {
                steps.push((done, total, item.to_owned()));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!((out.parts, out.files, out.skipped_rows), (5, 5, 0));
        assert!(out.bytes > 0);
        let total = 5 + index::STEPS;
        assert_eq!(steps.len(), total);
        assert_eq!(
            steps[0],
            (0, 0, "manifest.json".to_owned()),
            "the total is known once the manifest is in"
        );
        assert_eq!(
            steps[4],
            (4, total, "components-regs-001.jsonl.gz".to_owned())
        );
        // Then the index, a step a category, to the end (#1902).
        assert_eq!(steps[5], (5, total, "index: resistor".to_owned()));
        assert_eq!(
            steps[total - 1],
            (total - 1, total, "index: part numbers".to_owned())
        );
        assert!(steps.windows(2).all(|w| w[0].0 + 1 == w[1].0));
        let idx = index::read(&root).unwrap().unwrap();
        assert_eq!((idx.meta.parts, idx.meta.fetched_at), (5, 5_000));
        assert_eq!(idx.meta.categories["capacitor"], 2);
        assert_eq!(idx.meta.categories["regulator"], 1);
        // Stopped part way: the old index stands whole.
        let mut n = 0;
        let e = sync(
            &fake,
            testing::BASE,
            &root,
            6_000,
            &Call::default(),
            &mut |_, _, _| {
                n += 1;
                if n == 3 {
                    Err(Error::new(Code::Cancelled, "cancelled"))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        assert_eq!(index::read(&root).unwrap().unwrap().meta.fetched_at, 5_000);
        // Stopped while the index is built: the same.
        let e = sync(
            &fake,
            testing::BASE,
            &root,
            6_000,
            &Call::default(),
            &mut |_, _, item| match item {
                "index: capacitor" => Err(Error::new(Code::Cancelled, "cancelled")),
                _ => Ok(()),
            },
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        assert_eq!(index::read(&root).unwrap().unwrap().meta.fetched_at, 5_000);
        // A shard that doesn't read fails the sync naming it and keeps the old index.
        let mut broken = testing::fake("2026-11-07T00:00:00+00:00");
        broken.put(
            &format!("{}/components-res-001.jsonl.gz", testing::BASE),
            b"not gzip".to_vec(),
        );
        let e = sync(
            &broken,
            testing::BASE,
            &root,
            7_000,
            &Call::default(),
            &mut |_, _, _| Ok(()),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::PartsSourceRefused);
        assert_eq!(e.details["file"], "components-res-001.jsonl.gz");
        assert_eq!(index::read(&root).unwrap().unwrap().meta.fetched_at, 5_000);
    }

    #[test]
    fn two_syncs_on_threads_leave_one_index_whole() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jlc");
        let (a, b) = (
            testing::fake("2026-11-06T11:33:30+00:00"),
            testing::fake("2026-11-07T11:33:30+00:00"),
        );
        for _ in 0..8 {
            std::thread::scope(|s| {
                let (root, a, b) = (&root, &a, &b);
                let go = move |fake: &crate::fetch::Fake, now| {
                    sync(
                        fake,
                        testing::BASE,
                        root,
                        now,
                        &Call::default(),
                        &mut |_, _, _| Ok(()),
                    )
                };
                let ha = s.spawn(move || go(a, 1));
                let hb = s.spawn(move || go(b, 2));
                assert_eq!(ha.join().unwrap().unwrap().parts, 5);
                assert_eq!(hb.join().unwrap().unwrap().parts, 5);
            });
            let idx = index::read(&root).unwrap().unwrap();
            let m = &idx.meta;
            assert!(
                (m.fetched_at, m.created.as_str()) == (1, "2026-11-06T11:33:30+00:00")
                    || (m.fetched_at, m.created.as_str()) == (2, "2026-11-07T11:33:30+00:00"),
                "{m:?}"
            );
            assert_eq!(idx.keys().unwrap().by_key.len() as u64, m.parts);
            assert!(!root.join("next").exists() && !root.join("old").exists());
        }
    }
}
