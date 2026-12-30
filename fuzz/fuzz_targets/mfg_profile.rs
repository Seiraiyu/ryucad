//! Manufacturing profiles: no input panics the reader; one that reads
//! writes back the same; and each of its limits is, at sizes taken from
//! the bytes, a range or the reason there is none.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryucad::doc::canonical;
use ryucad::doc::mfg_profile::ProfileFile;
use ryucad::mfg::profile::over;
use ryukei::interval::Interval;
use ryumfg::{Var, Vars};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(file) = canonical::parse(text).and_then(|v| ProfileFile::from_json(&v)) else {
        return;
    };
    let written = canonical::to_string(&file.to_json());
    let again = ProfileFile::from_json(&canonical::parse(&written).unwrap())
        .unwrap_or_else(|e| panic!("{written}: {e}"));
    assert_eq!(again, file);
    let Ok(profile) = over(file, None) else {
        return;
    };
    let mut seed = data.iter().fold(0x9e37_79b9_7f4a_7c15u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
    });
    // Up to 100 mm, a tenth of a millimetre wide at most.
    let mut size = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let lo = (seed >> 40) as f64 / (1u64 << 24) as f64 * 0.1;
        let wide = (seed >> 20 & 0xf) as f64 * 1e-5 / 1.5;
        Interval::new(lo, lo + wide).unwrap()
    };
    for e in profile.limits.values().flatten() {
        let vars = Var::ALL
            .into_iter()
            .fold(Vars::default(), |v, x| v.with(x, size()));
        if let Ok(r) = e.limit.at(&vars) {
            assert!(r.lo() <= r.hi(), "{written}: {r:?}");
        }
        // With nothing measured, only a plain length has a value.
        let _ = e.limit.at(&Vars::default());
    }
});
