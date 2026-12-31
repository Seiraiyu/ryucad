//! Where KiCad's libraries are on this machine (design 1357, #1593):
//! KiCad's own variables, else an install's default folders, else the
//! parts cache's `kicad/` that `parts sync kicad` fills. Read only to make
//! library parts (`libcomp create --from`), never by a design.

use crate::error::{Code, Error, Result};
use std::path::{Path, PathBuf};

/// Where the libraries were found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum From {
    Variables,
    Install,
    Cache,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Libraries {
    pub from: From,
    pub symbols: PathBuf,
    pub footprints: PathBuf,
    /// Models on disk, where the install has them; `None` for the cache,
    /// whose models are fetched one at a time into `<cache>/models`.
    pub models: Option<PathBuf>,
    /// The parts cache's `kicad/` folder, models fetched into it.
    pub cache: Option<PathBuf>,
}

/// KiCad's default install folders on this platform, newest first.
pub fn default_installs() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        vec![PathBuf::from(
            "/Applications/KiCad/KiCad.app/Contents/SharedSupport",
        )]
    } else if cfg!(windows) {
        ["10.0", "9.0"]
            .iter()
            .map(|v| PathBuf::from(format!(r"C:\Program Files\KiCad\{v}\share\kicad")))
            .collect()
    } else {
        vec![
            PathBuf::from("/usr/share/kicad"),
            PathBuf::from("/usr/local/share/kicad"),
        ]
    }
}

impl Libraries {
    /// The libraries `env` (a variable's value), `installs` and `cache`
    /// (the parts cache's `kicad/`) give, in that order;
    /// `kicad_library_missing` where none does.
    pub fn find(
        env: &dyn Fn(&str) -> Option<String>,
        installs: &[PathBuf],
        cache: Option<&Path>,
    ) -> Result<Libraries> {
        let cache_dir = cache.map(Path::to_path_buf);
        for v in ["KICAD10", "KICAD9"] {
            let get = |k: &str| {
                env(&format!("{v}_{k}"))
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            };
            if let (Some(s), Some(f)) = (get("SYMBOL_DIR"), get("FOOTPRINT_DIR"))
                && s.is_dir()
                && f.is_dir()
            {
                return Ok(Libraries {
                    from: From::Variables,
                    symbols: s,
                    footprints: f,
                    models: get("3DMODEL_DIR").filter(|m| m.is_dir()),
                    cache: cache_dir,
                });
            }
        }
        for i in installs {
            let (s, f, m) = (i.join("symbols"), i.join("footprints"), i.join("3dmodels"));
            if s.is_dir() && f.is_dir() {
                return Ok(Libraries {
                    from: From::Install,
                    symbols: s,
                    footprints: f,
                    models: m.is_dir().then_some(m),
                    cache: cache_dir,
                });
            }
        }
        if let Some(dir) = cache.and_then(ryueda_parts::kicad::synced) {
            return Ok(Libraries {
                from: From::Cache,
                symbols: dir.join("symbols"),
                footprints: dir.join("footprints"),
                models: None,
                cache: cache_dir,
            });
        }
        let looked: Vec<String> = installs
            .iter()
            .map(|p| p.display().to_string())
            .chain(cache.map(|c| c.display().to_string()))
            .collect();
        Err(Error::new(
            Code::KicadLibraryMissing,
            "no KiCad library on this machine: install KiCad, or run ryueda parts sync kicad",
        )
        .with("command", "ryueda parts sync kicad")
        .with("looked", looked))
    }

    /// This machine's: its variables, `RYUEDA_KICAD_INSTALLS` (separated
    /// as PATH is; empty for none) or the default installs, and the parts
    /// cache under `cache_root`.
    pub fn here(cache_root: Option<&Path>) -> Result<Libraries> {
        let installs = match std::env::var_os(ryueda_parts::kicad::INSTALLS_VAR) {
            Some(v) => std::env::split_paths(&v)
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            None => default_installs(),
        };
        let cache = cache_root.map(|r| r.join(ryueda_parts::kicad::NAME));
        Libraries::find(&|k| std::env::var(k).ok(), &installs, cache.as_deref())
    }

    /// `<footprints>/<lib>.pretty/<name>.kicad_mod`, if there.
    pub fn footprint_file(&self, lib: &str, name: &str) -> Option<PathBuf> {
        let p = self
            .footprints
            .join(format!("{lib}.pretty"))
            .join(format!("{name}.kicad_mod"));
        p.is_file().then_some(p)
    }

    /// Every footprint, `<lib>:<name>`, sorted.
    pub fn footprint_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        let Ok(dirs) = std::fs::read_dir(&self.footprints) else {
            return out;
        };
        for d in dirs.flatten() {
            let path = d.path();
            let Some(lib) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".pretty"))
                .map(str::to_owned)
            else {
                continue;
            };
            let Ok(files) = std::fs::read_dir(&path) else {
                continue;
            };
            for f in files.flatten() {
                if let Some(n) = f
                    .file_name()
                    .to_str()
                    .and_then(|n| n.strip_suffix(".kicad_mod"))
                {
                    out.push(format!("{lib}:{n}"));
                }
            }
        }
        out.sort();
        out
    }

    /// Every symbol library, sorted: `.kicad_sym` files, and KiCad 10's
    /// `.kicad_symdir` folders.
    pub fn symbol_files(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(&self.symbols)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|e| e == "kicad_sym")
                    || crate::kicad::symbol::is_symdir(p)
            })
            .collect();
        out.sort();
        out
    }

    /// What `parts sources` says of them.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "from": self.from,
            "symbols": self.symbols,
            "footprints": self.footprints,
            "models": self.models,
            // Where a part's 3D model comes from (#1902): this install's
            // folder, or KiCad's own library, a file at a time.
            "models_from": if self.models.is_some() { "installed" } else { "fetched" },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(root: &Path) {
        std::fs::create_dir_all(root.join("symbols")).unwrap();
        std::fs::create_dir_all(root.join("footprints/A.pretty")).unwrap();
        std::fs::create_dir_all(root.join("3dmodels")).unwrap();
    }

    #[test]
    fn variables_then_installs_then_the_cache() {
        let d = tempfile::tempdir().unwrap();
        let (inst, var, cache) = (
            d.path().join("inst"),
            d.path().join("var"),
            d.path().join("cache"),
        );
        tree(&inst);
        tree(&var);
        let none = |_: &str| None::<String>;
        // Nothing anywhere.
        let e = Libraries::find(&none, &[], Some(&cache)).unwrap_err();
        assert_eq!(e.code, Code::KicadLibraryMissing);
        assert_eq!(e.details["command"], "ryueda parts sync kicad");
        // An install folder.
        let l = Libraries::find(&none, std::slice::from_ref(&inst), Some(&cache)).unwrap();
        assert_eq!(
            (l.from, l.symbols.clone()),
            (From::Install, inst.join("symbols"))
        );
        assert_eq!(l.models, Some(inst.join("3dmodels")));
        assert_eq!(l.json()["models_from"], "installed");
        // KiCad's variables win.
        let v = var.clone();
        let env = move |k: &str| match k {
            "KICAD9_SYMBOL_DIR" => Some(v.join("symbols").display().to_string()),
            "KICAD9_FOOTPRINT_DIR" => Some(v.join("footprints").display().to_string()),
            _ => None,
        };
        let l = Libraries::find(&env, std::slice::from_ref(&inst), Some(&cache)).unwrap();
        assert_eq!(
            (l.from, l.footprints.clone()),
            (From::Variables, var.join("footprints"))
        );
        assert_eq!(l.models, None);
        assert_eq!(l.json()["models_from"], "fetched");
    }

    #[test]
    fn a_synced_cache_is_found_and_the_fixture_reads_as_an_install() {
        let d = tempfile::tempdir().unwrap();
        let cache = d.path().join("kicad");
        let (fake, pins) = ryueda_parts::kicad::testing::site();
        ryueda_parts::kicad::sync::sync_pinned(
            &fake,
            ryueda_parts::kicad::testing::BASE,
            &cache,
            9,
            &Default::default(),
            &mut |_, _, _| Ok(()),
            &pins,
        )
        .unwrap();
        let l = Libraries::find(&|_: &str| None, &[], Some(&cache)).unwrap();
        assert_eq!(l.from, From::Cache);
        assert!(l.footprint_file("Package_TO_SOT_SMD", "SOT-23-5").is_some());
        assert_eq!(
            l.footprint_names(),
            [
                "Capacitor_SMD:C_0402_1005Metric",
                "Package_TO_SOT_SMD:SOT-23-5"
            ]
        );
        assert_eq!(l.symbol_files().len(), 1);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad-lib");
        let l = Libraries::find(&|_: &str| None, std::slice::from_ref(&fixture), None).unwrap();
        assert_eq!(l.models, Some(fixture.join("3dmodels")));
    }
}
