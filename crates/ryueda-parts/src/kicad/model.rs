//! KiCad's 3D models, one STEP file at a time at the pinned tag, into the
//! parts cache's `kicad/models/<Lib>.3dshapes/<file>` (question 1960: the
//! whole 9.0.9 archive is 663 MB, so `parts sync kicad` doesn't fetch
//! it). A model is kept once fetched; a request fetches it with the
//! daemon's lock released, as distributors are called.

use crate::error::{Code, Error, Result};
use crate::fetch::Fetch;
use crate::source::Call;
use std::path::{Path, PathBuf};

/// The most a model may be.
pub const MAX_MODEL: usize = 64 << 20;

/// Where models are fetched from, given the archives' base.
pub fn models_base(base: &str) -> String {
    format!("{base}/kicad-packages3D/-/raw/{}", super::VERSION)
}

/// `rel`'s two parts, `<Lib>.3dshapes` and `<file>.step`, or a refusal.
fn checked(rel: &str) -> Result<[&str; 2]> {
    let parts: Vec<&str> = rel.split('/').collect();
    let ok = parts.len() == 2
        && parts[0].ends_with(".3dshapes")
        && parts
            .iter()
            .all(|p| !p.is_empty() && *p != "." && *p != ".." && !p.contains('\\'))
        && parts[1].to_ascii_lowercase().ends_with(".step");
    if ok {
        Ok([parts[0], parts[1]])
    } else {
        Err(Error::new(
            Code::InvalidParam,
            format!("{rel} isn't <Lib>.3dshapes/<file>.step"),
        )
        .with("reason", "path")
        .with("model", rel))
    }
}

/// The model `rel` (`<Lib>.3dshapes/<file>.step`) where `root` (the
/// cache's `kicad/`) keeps it, if it does.
pub fn held(root: &Path, rel: &str) -> Option<PathBuf> {
    let [dir, file] = checked(rel).ok()?;
    let p = root.join("models").join(dir).join(file);
    p.is_file().then_some(p)
}

/// The model `rel`, fetched from `base` into `root` unless kept. Refused
/// unless it begins as a STEP file does (`ISO-10303-21;`) and is at most
/// [`MAX_MODEL`]; written through a temporary file, so a model is whole
/// or absent. ryueda parses it before a library takes it.
pub fn fetch_model(
    fetch: &dyn Fetch,
    base: &str,
    root: &Path,
    rel: &str,
    call: &Call,
) -> Result<PathBuf> {
    let [dir, file] = checked(rel)?;
    if let Some(p) = held(root, rel) {
        return Ok(p);
    }
    let url = format!("{}/{rel}", models_base(base));
    let body = fetch.get_at_most(&url, call, MAX_MODEL)?;
    let refuse = |reason: &str, m: String| {
        Error::new(Code::PartsSourceRefused, m)
            .with("source", super::NAME)
            .with("reason", reason)
            .with("model", rel)
    };
    if body.len() > MAX_MODEL {
        return Err(refuse(
            "too_large",
            format!("{url}: more than {MAX_MODEL} bytes"),
        ));
    }
    if !body.trim_ascii_start().starts_with(b"ISO-10303-21;") {
        return Err(refuse("not_step", format!("{url} isn't a STEP file")));
    }
    let folder = root.join("models").join(dir);
    std::fs::create_dir_all(&folder).map_err(|e| Error::io(&folder, &e))?;
    let dest = folder.join(file);
    let tmp = folder.join(format!(".{file}.part"));
    std::fs::write(&tmp, &body).map_err(|e| Error::io(&tmp, &e))?;
    std::fs::rename(&tmp, &dest).map_err(|e| Error::io(&dest, &e))?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
    const BASE: &str = "https://kicad.test/libraries";

    #[test]
    fn a_model_is_fetched_once_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let rel = "Package_TO_SOT_SMD.3dshapes/SOT-23-5.step";
        let url = format!("{}/{rel}", models_base(BASE));
        let fake = crate::fetch::Fake::default().with(&url, STEP.to_vec());
        let p = fetch_model(&fake, BASE, dir.path(), rel, &Call::default()).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), STEP);
        assert_eq!(held(dir.path(), rel), Some(p));
        // Kept: a second call fetches nothing.
        fetch_model(&fake, BASE, dir.path(), rel, &Call::default()).unwrap();
        assert_eq!(fake.calls().len(), 1);
    }

    #[test]
    fn what_isnt_step_or_leaves_the_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let rel = "Lib.3dshapes/x.step";
        let url = format!("{}/{rel}", models_base(BASE));
        let fake = crate::fetch::Fake::default().with(&url, b"<html>".to_vec());
        let e = fetch_model(&fake, BASE, dir.path(), rel, &Call::default()).unwrap_err();
        assert_eq!(e.details["reason"], "not_step");
        assert!(held(dir.path(), rel).is_none());
        let e = fetch_model(&fake, BASE, dir.path(), "../x.step", &Call::default()).unwrap_err();
        assert_eq!(e.details["reason"], "path");
    }
}
