//! scikit-rf (BSD-3-Clause), run as a Python process on Touchstone files
//! ryu-si writes (ryueda 12.D): `python3 skrf.py DIR` does each case of
//! `DIR/cases.json` and writes its answers as JSON. A reference installed
//! in the devcontainer only (`python3-scikit-rf`), never a dependency.
//! The answers go to `DIR/out.json`: scikit-rf prints notices on stdout
//! as it imports (a missing matplotlib).

use std::path::{Path, PathBuf};
use std::process::Command;

/// Set to `1`, a missing scikit-rf fails the comparison rather than
/// skipping it: full.yml sets it.
pub const REQUIRE: &str = "RYUEDA_REQUIRE_SKRF";

/// The script.
pub const SCRIPT: &str = include_str!("skrf.py");

pub fn required() -> bool {
    std::env::var(REQUIRE).as_deref() == Ok("1")
}

/// The Python to run (`RYUEDA_PYTHON`, else `python3`) and scikit-rf's
/// version, if it imports.
pub fn find() -> Option<(PathBuf, String)> {
    let exe = PathBuf::from(std::env::var_os("RYUEDA_PYTHON").unwrap_or_else(|| "python3".into()));
    let out = Command::new(&exe)
        .args(["-c", "import skrf; print(skrf.__version__)"])
        .output()
        .ok()?;
    // The last line: scikit-rf's notices come first.
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let v = text.lines().last().unwrap_or("").trim().to_owned();
    (out.status.success() && !v.is_empty()).then_some((exe, v))
}

/// The script run on `dir`: the JSON text it wrote, or what it printed
/// when it failed.
pub fn run(exe: &Path, dir: &Path) -> Result<String, String> {
    let script = dir.join("skrf_compare.py");
    std::fs::write(&script, SCRIPT).map_err(|e| format!("{}: {e}", script.display()))?;
    let out = Command::new(exe)
        .arg(&script)
        .arg(dir)
        .env("HOME", dir)
        .env("MPLCONFIGDIR", dir)
        .output()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    if !out.status.success() {
        return Err(format!(
            "scikit-rf failed ({}):\n{}{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    std::fs::read_to_string(dir.join("out.json")).map_err(|e| format!("no out.json: {e}"))
}
