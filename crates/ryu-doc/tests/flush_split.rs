//! #1054 / #1192, measurement only, never merged: where a Windows first
//! import's time goes, at 100,000 small files on the runner's own disk.
#![cfg(windows)]

use std::fs;
use std::io::Write;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[repr(C)]
struct IoStatusBlock {
    status: usize,
    information: usize,
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtFlushBuffersFileEx(
        file: *mut core::ffi::c_void,
        flags: u32,
        parameters: *const core::ffi::c_void,
        parameters_size: u32,
        io: *mut IoStatusBlock,
    ) -> i32;
}

/// ntifs.h: data and metadata written, the storage's cache not flushed.
const FLUSH_FLAGS_NO_SYNC: u32 = 0x2;
const N: usize = 100_000;

fn on(threads: usize, items: &[PathBuf], f: impl Fn(&PathBuf) + Sync) {
    let per = items.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for c in items.chunks(per) {
            let f = &f;
            s.spawn(move || c.iter().for_each(f));
        }
    });
}

fn paths(dir: &Path, n: usize) -> Vec<PathBuf> {
    (0..n)
        .map(|k| dir.join(format!("{:02x}", k % 256)).join(format!("{k:013}.json")))
        .collect()
}

/// Written as `write_atomic` writes with syncs deferred; with `sync`, each
/// is flushed on the writer's handle before the rename (the undeferred path).
fn write(paths: &[PathBuf], sync: bool) {
    for k in 0..256 {
        fs::create_dir_all(paths[0].parent().unwrap().parent().unwrap().join(format!("{k:02x}"))).unwrap();
    }
    let body = vec![b'x'; 300];
    on(8, paths, |p| {
        let tmp = p.with_extension("tmp");
        let mut f = fs::File::create(&tmp).unwrap();
        f.write_all(&body).unwrap();
        if sync {
            f.sync_all().unwrap();
        }
        drop(f);
        fs::rename(&tmp, p).unwrap();
    });
}

fn open(p: &Path) -> fs::File {
    fs::OpenOptions::new().write(true).open(p).unwrap()
}

fn no_sync(f: &fs::File) {
    let mut io = IoStatusBlock { status: 0, information: 0 };
    // SAFETY: `f` holds the handle open for the call; no parameters block.
    let s = unsafe { NtFlushBuffersFileEx(f.as_raw_handle(), FLUSH_FLAGS_NO_SYNC, std::ptr::null(), 0, &mut io) };
    assert!(s >= 0, "NtFlushBuffersFileEx: {s:#x}");
}

#[test]
#[ignore = "measurement only (#1054)"]
fn where_a_first_import_goes() {
    let base = PathBuf::from(std::env::var_os("RYU_FLUSH_DIR").expect("RYU_FLUSH_DIR"));
    let leg = |name: &str, n: usize, run: &dyn Fn(&[PathBuf])| {
        let dir = base.join(name);
        let ps = paths(&dir, n);
        let t = Instant::now();
        run(&ps);
        println!("#1054 {name}: {n} files {:?}", t.elapsed());
    };
    leg("write-only", N, &|ps| write(ps, false));
    leg("write+reopen", N, &|ps| {
        write(ps, false);
        on(16, ps, |p| drop(open(p)));
    });
    leg("today-16", N, &|ps| {
        write(ps, false);
        on(16, ps, |p| open(p).sync_all().unwrap());
    });
    leg("today-1", N / 20, &|ps| {
        write(ps, false);
        on(1, ps, |p| open(p).sync_all().unwrap());
    });
    leg("today-64", N, &|ps| {
        write(ps, false);
        on(64, ps, |p| open(p).sync_all().unwrap());
    });
    leg("no-sync+one", N, &|ps| {
        write(ps, false);
        on(16, ps, |p| no_sync(&open(p)));
        open(&ps[0]).sync_all().unwrap();
    });
    leg("undeferred-8", N, &|ps| write(ps, true));
}
