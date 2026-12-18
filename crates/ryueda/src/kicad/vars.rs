//! Where a KiCad path variable (`${KICAD10_3DMODEL_DIR}`, `${KIPRJMOD}`,
//! any other) points, for the files imports look for: the folders given
//! (`--models`, `--spice`), the environment, the newest installed KiCad's
//! `kicad_common.json`, then KiCad's default library folders, in that
//! order (ryueda 22.C, #1575). Only what a file holds is ever written,
//! so where it was found changes nothing committed.

use std::path::{Path, PathBuf};

/// Where a place came from, as an answer says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum From {
    /// The project's own folder (`${KIPRJMOD}`, or beside the file).
    Project,
    /// A folder the command was given.
    Given,
    Environment,
    /// The newest installed KiCad's `kicad_common.json`.
    KicadCommon,
    /// KiCad's default library folder for the variable's version.
    Default,
}

/// One folder a variable may stand for, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub from: From,
    pub dir: PathBuf,
}

/// What variables stand for on this machine, read once per import.
#[derive(Clone, Debug, Default)]
pub struct Vars {
    pub project: Option<PathBuf>,
    pub given: Vec<PathBuf>,
    /// The environment's value of a name.
    pub env: std::collections::BTreeMap<String, String>,
    /// The newest `kicad_common.json`'s `environment.vars`.
    pub common: std::collections::BTreeMap<String, String>,
    /// KiCad's install folders (`share/kicad`), newest first.
    pub installs: Vec<PathBuf>,
}

/// The variable a KiCad path starts with, and the rest of the path:
/// `${NAME}/a/b` and `$(NAME)/a/b` give `("NAME", "a/b")`.
pub fn split(path: &str) -> Option<(&str, &str)> {
    let close = if path.starts_with("${") {
        '}'
    } else if path.starts_with("$(") {
        ')'
    } else {
        return None;
    };
    let end = path.find(close)?;
    Some((
        &path[2..end],
        path[end + 1..].trim_start_matches(['/', '\\']),
    ))
}

/// The folder under a KiCad install a variable names by its suffix.
fn install_dir(name: &str) -> Option<&'static str> {
    if name == "KISYS3DMOD" || (name.starts_with("KICAD") && name.ends_with("_3DMODEL_DIR")) {
        Some("3dmodels")
    } else if name.starts_with("KICAD") && name.ends_with("_SYMBOL_DIR") {
        Some("symbols")
    } else if name.starts_with("KICAD") && name.ends_with("_FOOTPRINT_DIR") {
        Some("footprints")
    } else {
        None
    }
}

impl Vars {
    /// What `name` may stand for, in the order to try them.
    pub fn places(&self, name: &str) -> Vec<Place> {
        let mut out = Vec::new();
        if name == "KIPRJMOD" {
            if let Some(p) = &self.project {
                out.push(Place {
                    from: From::Project,
                    dir: p.clone(),
                });
            }
            return out;
        }
        out.extend(self.given.iter().map(|d| Place {
            from: From::Given,
            dir: d.clone(),
        }));
        if let Some(v) = self.env.get(name).filter(|v| !v.is_empty()) {
            out.push(Place {
                from: From::Environment,
                dir: PathBuf::from(v),
            });
        }
        if let Some(v) = self.common.get(name).filter(|v| !v.is_empty()) {
            out.push(Place {
                from: From::KicadCommon,
                dir: PathBuf::from(v),
            });
        }
        if let Some(sub) = install_dir(name) {
            out.extend(self.installs.iter().map(|i| Place {
                from: From::Default,
                dir: i.join(sub),
            }));
        }
        out
    }

    /// This machine's: the environment, the newest KiCad's
    /// `kicad_common.json` and its default folders.
    pub fn of_machine(project: Option<&Path>, given: &[PathBuf]) -> Vars {
        let env = std::env::vars()
            .filter(|(k, _)| k.starts_with("KICAD") || k == "KISYS3DMOD")
            .collect();
        Vars {
            project: project.map(Path::to_path_buf),
            given: given.to_vec(),
            env,
            common: config_dir().map(|d| common_vars(&d)).unwrap_or_default(),
            installs: crate::kicadlib::default_installs(),
        }
    }
}

/// KiCad's config folder on this OS (holding a folder per version).
fn config_dir() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("APPDATA").map(|d| d.join("kicad"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Preferences/kicad"))
    } else {
        var("XDG_CONFIG_HOME")
            .or_else(|| var("HOME").map(|h| h.join(".config")))
            .map(|d| d.join("kicad"))
    }
}

/// The newest version folder's `kicad_common.json` `environment.vars`
/// under `config` (empty when there is none, or it doesn't read).
pub fn common_vars(config: &Path) -> std::collections::BTreeMap<String, String> {
    let Ok(dir) = std::fs::read_dir(config) else {
        return Default::default();
    };
    let version = |n: &str| -> Option<(u32, u32)> {
        let (a, b) = n.split_once('.')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    };
    let newest = dir
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let n = e.file_name().to_str()?.to_owned();
            Some((version(&n)?, e.path()))
        })
        .filter(|(_, p)| p.join("kicad_common.json").is_file())
        .max_by_key(|(v, _)| *v);
    let Some((_, dir)) = newest else {
        return Default::default();
    };
    let Ok(text) = std::fs::read_to_string(dir.join("kicad_common.json")) else {
        return Default::default();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Default::default();
    };
    v["environment"]["vars"]
        .as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_splits_into_its_variable_and_the_rest() {
        assert_eq!(
            split("${KICAD10_3DMODEL_DIR}/A.3dshapes/b.step"),
            Some(("KICAD10_3DMODEL_DIR", "A.3dshapes/b.step"))
        );
        assert_eq!(split("$(KIPRJMOD)\\m.step"), Some(("KIPRJMOD", "m.step")));
        assert_eq!(split("models/m.step"), None);
    }

    #[test]
    fn a_variable_is_tried_given_then_environment_then_kicad_common_then_default() {
        let v = Vars {
            project: Some("/p".into()),
            given: vec!["/given".into()],
            env: [("KICAD10_3DMODEL_DIR".to_owned(), "/env".to_owned())].into(),
            common: [
                ("KICAD10_3DMODEL_DIR".to_owned(), "/common".to_owned()),
                ("MY_LIBS".to_owned(), "/mine".to_owned()),
            ]
            .into(),
            installs: vec!["/usr/share/kicad".into()],
        };
        let got: Vec<(From, PathBuf)> = v
            .places("KICAD10_3DMODEL_DIR")
            .into_iter()
            .map(|p| (p.from, p.dir))
            .collect();
        assert_eq!(
            got,
            [
                (From::Given, PathBuf::from("/given")),
                (From::Environment, PathBuf::from("/env")),
                (From::KicadCommon, PathBuf::from("/common")),
                (From::Default, PathBuf::from("/usr/share/kicad/3dmodels")),
            ]
        );
        // Any version, and a user's own variable, the same way.
        assert_eq!(
            v.places("KICAD11_3DMODEL_DIR").last().unwrap().dir,
            PathBuf::from("/usr/share/kicad/3dmodels")
        );
        assert_eq!(v.places("MY_LIBS")[1].dir, PathBuf::from("/mine"));
        // The project's folder is KIPRJMOD's alone.
        assert_eq!(
            v.places("KIPRJMOD"),
            [Place {
                from: From::Project,
                dir: "/p".into()
            }]
        );
    }

    #[test]
    fn the_newest_kicad_commons_vars_are_read() {
        let d = tempfile::tempdir().unwrap();
        for (ver, val) in [("9.0", "/nine"), ("10.0", "/ten")] {
            std::fs::create_dir_all(d.path().join(ver)).unwrap();
            std::fs::write(
                d.path().join(ver).join("kicad_common.json"),
                format!(r#"{{"environment": {{"vars": {{"KICAD_USER_3DMODEL_DIR": "{val}"}}}}}}"#),
            )
            .unwrap();
        }
        std::fs::create_dir_all(d.path().join("scratch")).unwrap();
        assert_eq!(common_vars(d.path())["KICAD_USER_3DMODEL_DIR"], "/ten");
        std::fs::write(
            d.path().join("10.0/kicad_common.json"),
            r#"{"environment": {"vars": null}}"#,
        )
        .unwrap();
        assert!(common_vars(d.path()).is_empty());
    }
}
