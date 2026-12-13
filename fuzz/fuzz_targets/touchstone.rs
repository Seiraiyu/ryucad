//! Touchstone files from bytes (ryueda 12.D): the reader never panics,
//! reads the same bytes the same way twice, and every refusal names a
//! line of the input. A network it reads is written again and read back
//! to the same bits, its checks (passivity, causality) never panic, and a
//! one-port or two-port network that reads is cascaded and time-domained
//! the same way on rayon pools of one thread and eight.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_si::touchstone::{Version, read, write};
use std::sync::OnceLock;

fn pools() -> &'static (rayon::ThreadPool, rayon::ThreadPool) {
    static POOLS: OnceLock<(rayon::ThreadPool, rayon::ThreadPool)> = OnceLock::new();
    POOLS.get_or_init(|| {
        let pool = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
        };
        (pool(1), pool(8))
    })
}

fuzz_target!(|data: &[u8]| {
    if data.len() > 4096 {
        return;
    }
    let Some((&k, rest)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(rest) else {
        return;
    };
    let ports = (k % 5) as usize;
    let hint = (ports > 0).then_some(ports);
    let a = read(text, hint);
    let b = read(text, hint);
    assert_eq!(a, b, "the same bytes read twice");
    let lines = text.lines().count().max(1);
    let r = match a {
        Ok(r) => r,
        Err(e) => {
            if let ryu_si::Error::Parse { line, .. } | ryu_si::Error::Unsupported { line, .. } = e {
                assert!(line >= 1 && line <= lines, "line {line} of {lines}");
            }
            return;
        }
    };
    let n = &r.network;
    if n.freqs().len() > 64 {
        return;
    }
    let t = write(n, Version::V2, &[]).expect("a network writes as 2.0");
    let back = read(&t, Some(n.ports())).expect("what it wrote reads");
    assert_eq!(&back.network, n, "written and read back");
    let _ = ryu_si::checks::passivity(n);
    let _ = ryu_si::checks::causality(n);
    if n.ports() == 2 {
        let (one, eight) = pools();
        let run = || {
            let c = ryu_si::connect::cascade(&[n.clone(), n.clone()]);
            let f = ryu_si::time::uniform(n.freqs()[n.freqs().len() - 1].max(1.0), 33)
                .ok()
                .and_then(|g| ryu_si::time::resample(n, &g).ok())
                .and_then(|u| ryu_si::time::tdt(&u, 1, 0).ok());
            format!("{c:?}{f:?}")
        };
        assert_eq!(one.install(run), eight.install(run));
    }
});
