//! ngspice (BSD-3-Clause), run as a process in batch mode: `ngspice -b
//! -r <raw> <netlist>`, which runs every analysis the netlist holds and
//! writes their answers to a raw file (binary unless
//! `SPICE_ASCIIRAWFILE=1`; `raw` reads both). The netlist is given as it
//! is, with no `.control` block, so ngspice runs exactly the analyses
//! ryu-spice runs; it is a reference installed in the devcontainer only,
//! never a dependency.

use crate::raw::{self, Plot};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Set to `1`, a missing ngspice (or ryueda binary) fails the comparison
/// rather than skipping it: full.yml sets it.
pub const REQUIRE: &str = "RYUEDA_REQUIRE_NGSPICE";

/// Whether a missing reference must fail.
pub fn required() -> bool {
    std::env::var(REQUIRE).as_deref() == Ok("1")
}

/// The ngspice to run (`RYUEDA_NGSPICE`, else `ngspice` on the PATH)
/// and its version line, if it answers `-v`.
pub fn find() -> Option<(PathBuf, String)> {
    let exe = PathBuf::from(std::env::var_os("RYUEDA_NGSPICE").unwrap_or_else(|| "ngspice".into()));
    let out = Command::new(&exe).arg("-v").output().ok()?;
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let version = text.lines().find(|l| l.contains("ngspice-")).map(|l| {
        l.trim_matches(|c: char| c == '*' || c.is_whitespace())
            .to_owned()
    })?;
    Some((exe, version))
}

/// `text` run by ngspice in `dir` (as `<name>.cir`, answering
/// `<name>.raw`): every plot, or what ngspice printed when it refused or
/// wrote no answer. `HOME` is `dir`, so no person's `.spiceinit` is
/// read.
pub fn run(exe: &Path, dir: &Path, name: &str, text: &str) -> Result<Vec<Plot>, String> {
    let cir = dir.join(format!("{name}.cir"));
    let rawfile = dir.join(format!("{name}.raw"));
    std::fs::write(&cir, text).map_err(|e| format!("{}: {e}", cir.display()))?;
    let _ = std::fs::remove_file(&rawfile);
    let out = Command::new(exe)
        .arg("-b")
        .arg("-r")
        .arg(&rawfile)
        .arg(&cir)
        .current_dir(dir)
        .env("HOME", dir)
        .output()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    let said =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let refused = said
        .lines()
        .any(|l| l.trim_start().to_ascii_lowercase().starts_with("error"));
    if !out.status.success() || refused {
        return Err(format!("ngspice refused {name} ({}):\n{said}", out.status));
    }
    let bytes = std::fs::read(&rawfile)
        .map_err(|e| format!("ngspice wrote no {}: {e}\n{said}", rawfile.display()))?;
    raw::read(&bytes).map_err(|e| format!("{}: {e}", rawfile.display()))
}
