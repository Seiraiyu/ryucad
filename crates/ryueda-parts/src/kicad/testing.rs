//! A small KiCad library in KiCad's archive shapes, written by us (no
//! KiCad library file is committed): ryueda's `tests/data/kicad-lib`
//! symbol library and footprints, tarred and gzipped as GitLab serves
//! its archives.

use super::Pin;
use sha2::{Digest, Sha256};

pub const BASE: &str = "https://kicad.test/libraries";

/// A gzipped tar of `files` (path, bytes), a pax global header first as
/// `git archive` writes one. Paths are written raw, so a test can give
/// one through `..`.
pub fn archive_with(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    let mut pax = tar::Header::new_ustar();
    pax.set_entry_type(tar::EntryType::XGlobalHeader);
    pax.set_size(0);
    pax.set_cksum();
    b.append(&pax, std::io::empty()).expect("in memory");
    for (path, bytes) in files {
        let mut h = tar::Header::new_old();
        h.set_size(bytes.len() as u64);
        h.set_mode(0o644);
        h.set_entry_type(tar::EntryType::Regular);
        let name = &mut h.as_old_mut().name;
        assert!(path.len() < name.len(), "{path}: too long for a tar name");
        name[..path.len()].copy_from_slice(path.as_bytes());
        h.set_cksum();
        b.append(&h, *bytes).expect("in memory");
    }
    crate::jlc::testing::gz(&b.into_inner().expect("in memory"))
}

pub const SYMBOLS: &str =
    include_str!("../../../ryueda/tests/data/kicad-lib/symbols/Ryu_Parts.kicad_sym");
pub const SOT23_5: &str = include_str!(
    "../../../ryueda/tests/data/kicad-lib/footprints/Package_TO_SOT_SMD.pretty/SOT-23-5.kicad_mod"
);
pub const C0402: &str = include_str!(
    "../../../ryueda/tests/data/kicad-lib/footprints/Capacitor_SMD.pretty/C_0402_1005Metric.kicad_mod"
);

fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// The fixture's two archives, each by its path under the base, and the
/// pins that match them.
pub fn archives() -> (Vec<(String, Vec<u8>)>, Vec<Pin>) {
    let v = super::VERSION;
    let syms = archive_with(&[(
        &format!("kicad-symbols-{v}/Ryu_Parts.kicad_sym"),
        SYMBOLS.as_bytes(),
    )]);
    let fps = archive_with(&[
        (
            &format!("kicad-footprints-{v}/Package_TO_SOT_SMD.pretty/SOT-23-5.kicad_mod"),
            SOT23_5.as_bytes(),
        ),
        (
            &format!("kicad-footprints-{v}/Capacitor_SMD.pretty/C_0402_1005Metric.kicad_mod"),
            C0402.as_bytes(),
        ),
    ]);
    let mut pins = super::pins();
    pins[0].sha256 = hex(&syms);
    pins[1].sha256 = hex(&fps);
    let files = vec![
        (pins[0].archive.clone(), syms),
        (pins[1].archive.clone(), fps),
    ];
    (files, pins)
}

/// `RYUEDA_KICAD_SHA256`'s value for [`archives`].
pub fn sha_var(pins: &[Pin]) -> String {
    pins.iter()
        .map(|p| {
            let repo = p.top.trim_end_matches(&format!("-{}", super::VERSION));
            format!("{repo}={}", p.sha256)
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// The fixture's archives as a fake fetcher at [`BASE`], with its pins.
pub fn site() -> (crate::fetch::Fake, Vec<Pin>) {
    let (files, pins) = archives();
    let fake = files
        .into_iter()
        .fold(crate::fetch::Fake::default(), |f, (a, b)| {
            f.with(&format!("{BASE}/{a}"), b)
        });
    (fake, pins)
}
