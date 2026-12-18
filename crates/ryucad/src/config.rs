//! Settings and preferences. A setting goes in the project (Git) only if
//! someone checking out a commit needs it to rebuild or understand the
//! model; anything that only changes how one person looks at it is a user
//! preference, kept in the OS config folder. Both have a fixed schema, and
//! every key can be read and set by agents as well as the app.

use crate::Cad;
use crate::doc::files::Manifest;
use crate::error::{Code, Error, Result};
use crate::units::Unit;
use ryu_review::url_ok;
use ryu_session::prefs::{self, Schema};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub use ryu_session::prefs::PREFERENCES;

/// Overrides the config folder (tests, and anyone who wants another).
pub const CONFIG_DIR_VAR: &str = Cad::CONFIG_DIR_VAR;

impl Schema for Cad {
    const CONFIG_DIR_VAR: &'static str = "RYUCAD_CONFIG_DIR";

    fn accepts(name: &str, value: &Value) -> bool {
        key(name).is_ok_and(|k| k.scope != Scope::Project && k.check(value).is_ok())
    }

    fn default_of(name: &str) -> Option<Value> {
        key(name).ok().map(|k| (k.default)())
    }

    /// The lib's unit tests never read or write the user's real
    /// preferences (another session's app rewrote them mid-run, #406):
    /// without the variable they share a folder of their own, made once
    /// per test process and empty to start with.
    #[cfg(test)]
    fn fallback_dir() -> Option<PathBuf> {
        static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        Some(
            DIR.get_or_init(|| tempfile::tempdir().expect("a temporary config folder"))
                .path()
                .to_path_buf(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// In `ryucad.json`, in Git.
    Project,
    /// In the user's preferences file.
    User,
    /// In the user's own file for one project, `projects/<BLAKE3 of the
    /// canonical path>.json` in the config folder: never in the project
    /// or Git (design 1087, #1271).
    Local,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Project => "project",
            Scope::User => "user",
            Scope::Local => "local",
        }
    }

    pub fn parse(s: &str) -> Result<Scope> {
        match s {
            "project" => Ok(Scope::Project),
            "user" => Ok(Scope::User),
            "local" => Ok(Scope::Local),
            _ => Err(Error::new(
                Code::InvalidSetting,
                format!("unknown scope {s:?}; use project, user or local"),
            )),
        }
    }
}

/// What values a key takes.
enum Rule {
    OneOf(&'static [&'static str]),
    Bool,
    Int(i64, i64),
    /// A finite number from the first to the second.
    Number(f64, f64),
    /// A length as text (`10 um`) or a bare number (the project's unit)
    /// from zero to this many metres.
    Length(f64),
    Paths(usize),
    Object,
    Url,
    /// A URL as `Url` takes, or `""` for none.
    UrlOrEmpty,
    /// `{command id: [chord, …]}`: [`command_id_ok`] ids, at most
    /// [`MAX_CHORDS`] [`chord_ok`] chords each.
    Keys,
    /// A saved tile layout: an object with a whole `format` of at least 1.
    /// The app reads the rest, and keeps a newer format's as its default.
    Layout,
    /// `{button number: command id}`: numbers 0 to 31 as strings, each a
    /// [`command_id_ok`] id or `""` to unbind (a SpaceMouse's buttons).
    Buttons,
}

struct Key {
    name: &'static str,
    scope: Scope,
    rule: Rule,
    default: fn() -> Value,
    about: &'static str,
}

const KEYS: &[Key] = &[
    Key {
        name: "default_unit",
        scope: Scope::Project,
        rule: Rule::OneOf(&["m", "cm", "mm", "um", "in", "ft"]),
        default: || json!("mm"),
        about: "the unit bare numbers take",
    },
    Key {
        name: "drawing.standard",
        scope: Scope::Project,
        rule: Rule::OneOf(&["asme", "iso"]),
        default: || json!("asme"),
        about: "the drafting standard drawings follow unless one says another",
    },
    Key {
        name: "check.thin_wall",
        scope: Scope::Project,
        rule: Rule::Length(0.01),
        default: || json!("10 um"),
        about: "how close two faces of a solid may lie before check warns (faces_too_close); 0 turns it off",
    },
    Key {
        name: "ui.theme",
        scope: Scope::User,
        rule: Rule::OneOf(&["system", "light", "dark"]),
        default: || json!("system"),
        about: "the app's colours",
    },
    Key {
        name: "ui.style",
        scope: Scope::User,
        rule: Rule::OneOf(&["drafting", "graphite", "studio"]),
        default: || json!("drafting"),
        about: "the app's look: palette, corners and spacing",
    },
    Key {
        name: "ui.navigation",
        scope: Scope::User,
        rule: Rule::OneOf(&["ryucad", "solidworks", "onshape"]),
        default: || json!("ryucad"),
        about: "mouse and keys for orbit, pan and zoom",
    },
    Key {
        name: "ui.keys",
        scope: Scope::User,
        rule: Rule::Keys,
        default: || json!({}),
        about: "the app's key bindings over its defaults: {command id: [chord, …]}, [] unbinds",
    },
    Key {
        name: "ui.layout",
        scope: Scope::User,
        rule: Rule::Layout,
        default: || json!({}),
        about: "the app's tiles: which are open, where, and how big ({} is the default layout)",
    },
    Key {
        name: "ui.tree",
        scope: Scope::Local,
        rule: Rule::Layout,
        default: || json!({}),
        about: "the app's tree rows opened or closed by hand in this project: \
                {format: 1, open: {row id: true or false}} ({} is none)",
    },
    Key {
        name: "ui.notify",
        scope: Scope::User,
        rule: Rule::OneOf(&["all", "errors", "off"]),
        default: || json!("all"),
        about: "which toasts the app shows: everything, only failures, or none",
    },
    Key {
        name: "ui.motion",
        scope: Scope::User,
        rule: Rule::OneOf(&["animate", "reduce"]),
        default: || json!("animate"),
        about: "whether the app's camera eases to new views and glides after a drag (reduce turns both off)",
    },
    Key {
        name: "ui.orbit",
        scope: Scope::User,
        rule: Rule::OneOf(&["free", "turntable"]),
        default: || json!("free"),
        about: "how the app's orbit turns: freely about the screen's axes, or as a turntable about ui.orbit_up",
    },
    Key {
        name: "ui.orbit_up",
        scope: Scope::User,
        rule: Rule::OneOf(&["z", "y"]),
        default: || json!("z"),
        about: "the model axis a turntable orbit turns about",
    },
    Key {
        name: "ui.orbit_pivot",
        scope: Scope::User,
        rule: Rule::OneOf(&["centre", "cursor"]),
        default: || json!("centre"),
        about: "what an orbit turns about: the centre of what the view shows, or the model under the pointer",
    },
    Key {
        name: "ui.glide",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether an orbit or pan glides on after a quick drag (ui.motion reduce turns it off too)",
    },
    Key {
        name: "input.spacemouse",
        scope: Scope::User,
        rule: Rule::OneOf(&["auto", "off"]),
        default: || json!("auto"),
        about: "whether the app reads a 3Dconnexion SpaceMouse: auto (when one is found) or off",
    },
    Key {
        name: "input.spacemouse_speed",
        scope: Scope::User,
        rule: Rule::Number(0.1, 10.0),
        default: || json!(1.0),
        about: "how fast a SpaceMouse moves the view, 0.1 to 10",
    },
    Key {
        name: "input.spacemouse_dominant",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(false),
        about: "a SpaceMouse moves along only its most deflected axis at a time",
    },
    Key {
        name: "input.spacemouse_lock",
        scope: Scope::User,
        rule: Rule::OneOf(&["none", "rotation", "translation"]),
        default: || json!("none"),
        about: "a SpaceMouse's rotation or translation turned off",
    },
    Key {
        name: "input.spacemouse_buttons",
        scope: Scope::User,
        rule: Rule::Buttons,
        default: || json!({}),
        about: "a SpaceMouse's buttons over their defaults: {button number: command id}, \"\" unbinds",
    },
    Key {
        name: "ui.scale",
        scope: Scope::User,
        rule: Rule::Number(MIN_SCALE, MAX_SCALE),
        default: || json!(1.0),
        about: "how big the app draws its text and controls (1 is the default size)",
    },
    Key {
        name: "ui.contrast",
        scope: Scope::User,
        rule: Rule::OneOf(&["normal", "high"]),
        default: || json!("normal"),
        about: "the app's colours: its look's own, or one high-contrast palette per theme",
    },
    Key {
        name: "view.follow_work",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(false),
        about: "whether the app keeps what agents change in frame (View > Follow agents' work)",
    },
    Key {
        name: "display.quality",
        scope: Scope::User,
        rule: Rule::OneOf(&["coarse", "normal", "fine"]),
        default: || json!("normal"),
        about: "how finely the model is meshed for display",
    },
    Key {
        name: "display.edges",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether edges are drawn",
    },
    Key {
        name: "display.sketches",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether sketches are drawn",
    },
    Key {
        name: "display.datums",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether datums, paths and helices are drawn",
    },
    Key {
        name: "display.threads",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether tapped holes' cosmetic threads are drawn",
    },
    Key {
        name: "display.annotations",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether the app draws annotations' pins over the model",
    },
    Key {
        name: "display.assumptions",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether the app draws uncertainty marks (design 1087) over the model",
    },
    Key {
        name: "display.nav_cube",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether the navigation cube is drawn in the viewport's corner",
    },
    Key {
        name: "display.triad",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether the axis triad is drawn in the viewport's corner",
    },
    Key {
        name: "display.origin",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(false),
        about: "whether the shown model's origin axes and planes are drawn",
    },
    Key {
        name: "display.gpu_memory",
        scope: Scope::User,
        rule: Rule::Int(1 << 26, 1 << 40),
        default: || json!(2u64 << 30),
        about: "how many bytes of meshes a window keeps on its graphics adapter",
    },
    Key {
        name: "display.mesh_cache_mib",
        scope: Scope::User,
        rule: Rule::Int(16, 65536),
        default: || json!(256),
        about: "the daemon's memory for display meshes",
    },
    Key {
        name: "cache.max_bytes",
        scope: Scope::User,
        rule: Rule::Int(1 << 26, 1 << 44),
        default: || json!(crate::cache::DEFAULT_MAX_BYTES),
        about: "how much the disk cache of results and meshes may hold",
    },
    Key {
        name: "cache.remote",
        scope: Scope::User,
        rule: Rule::UrlOrEmpty,
        default: || json!(""),
        about: "the shared cache server a released build reads through and writes behind \
                (`ryucad.cache.1`); empty for none",
    },
    Key {
        name: "cache.remote_write",
        scope: Scope::User,
        rule: Rule::Bool,
        default: || json!(true),
        about: "whether this machine writes what it builds to the shared cache (its token \
                must allow it)",
    },
    Key {
        name: "cache.remote_timeout_ms",
        scope: Scope::User,
        rule: Rule::Int(100, 60_000),
        default: || json!(2000),
        about: "how long a request to the shared cache may take before it is skipped",
    },
    Key {
        name: "components.max_age",
        scope: Scope::User,
        rule: Rule::Int(3_600, 31_536_000),
        default: || json!(2_592_000),
        about: "how old, in seconds, a synced catalogue series may be before components search and show warn (components_cache_stale)",
    },
    Key {
        name: "daemon.poll_ms",
        scope: Scope::User,
        rule: Rule::Int(50, 5000),
        default: || json!(250),
        about: "how often a watched daemon checks the files",
    },
    Key {
        name: "daemon.publish_quiet_ms",
        scope: Scope::User,
        rule: Rule::Int(10, 5000),
        default: || json!(ryu_session::publish::QUIET_MS),
        about: "how long a watched daemon waits with no request before telling subscribers \
                what a burst of requests changed; a change this long after the last is told \
                at once",
    },
    Key {
        name: "daemon.publish_max_ms",
        scope: Scope::User,
        rule: Rule::Int(100, 60_000),
        default: || json!(ryu_session::publish::MAX_MS),
        about: "how long at most a watched daemon waits to tell subscribers of a change, \
                however busy it is",
    },
    Key {
        name: "session.max_memory",
        scope: Scope::User,
        rule: Rule::Int(1 << 29, 1 << 44),
        default: || json!(crate::budget::default_max()),
        about: "how many bytes of parts' rebuilds and display meshes a daemon holds between \
                requests (a quarter of the machine's memory, at most 8 GiB, by default)",
    },
    Key {
        name: "heal.budget",
        scope: Scope::User,
        rule: Rule::Int(1, 1 << 62),
        default: || json!(crate::import::DEFAULT_HEAL_BUDGET),
        about: "how many work units healing one imported body may take before it fails \
                alone with import_budget_exceeded",
    },
    Key {
        name: "edit.budget",
        scope: Scope::User,
        rule: Rule::Int(1, 1 << 62),
        default: || json!(crate::tweak::DEFAULT_EDIT_BUDGET),
        about: "how many work units a direct edit (delete_face, or a face tweak with \
                topology change or blends rebuild) may take before it fails with \
                edit_budget_exceeded",
    },
    Key {
        name: "daemon.rescan_s",
        scope: Scope::User,
        rule: Rule::Int(5, 3600),
        default: || json!(60),
        about: "how often a daemon checks every file, though file events say what changed",
    },
    Key {
        name: "review.url",
        scope: Scope::User,
        rule: Rule::Url,
        default: || json!("https://review.seiraiyu.com"),
        about: "the hosted review service `ryucad review` talks to",
    },
    Key {
        name: "pdm.dependents",
        scope: Scope::User,
        rule: Rule::Paths(100),
        default: || json!([]),
        about: "folders holding projects that depend on this one, which where-used searches \
                (each a project, or a folder of projects)",
    },
    Key {
        name: "app.recent_projects",
        scope: Scope::User,
        rule: Rule::Paths(20),
        default: || json!([]),
        about: "recently opened projects, newest first",
    },
    Key {
        name: "app.window",
        scope: Scope::User,
        rule: Rule::Object,
        default: || json!({}),
        about: "the app's window geometry and panel layout",
    },
];

fn key(name: &str) -> Result<&'static Key> {
    KEYS.iter().find(|k| k.name == name).ok_or_else(|| {
        Error::new(Code::UnknownSetting, format!("no setting {name:?}"))
            .with("key", name)
            .with("known", KEYS.iter().map(|k| k.name).collect::<Vec<_>>())
    })
}

/// A length setting's text: a string as written, a number as a bare
/// number (the project's unit).
fn length_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The scope a key belongs to.
pub fn scope_of(name: &str) -> Result<Scope> {
    key(name).map(|k| k.scope)
}

impl Key {
    fn check(&self, v: &Value) -> Result<()> {
        let ok = match &self.rule {
            Rule::OneOf(allowed) => v.as_str().is_some_and(|s| allowed.contains(&s)),
            Rule::Bool => v.is_boolean(),
            Rule::Int(lo, hi) => v.as_i64().is_some_and(|n| (*lo..=*hi).contains(&n)),
            Rule::Number(lo, hi) => v.as_f64().is_some_and(|n| (*lo..=*hi).contains(&n)),
            // A bare number is in the project's unit, which only the
            // manifest knows: here it need only be a length at all, and
            // `validate_project` judges its cap (#1437's review). A length
            // with its unit is judged here.
            Rule::Length(max) => length_text(v).is_some_and(|t| match t.trim().parse::<f64>() {
                Ok(n) => n.is_finite() && n >= 0.0,
                Err(_) => crate::units::Quantity::parse(&t, Unit::Mm).is_ok_and(|q| {
                    q.dim() == crate::units::Dim::LENGTH && (0.0..=*max).contains(&q.meters())
                }),
            }),
            Rule::Paths(max) => v.as_array().is_some_and(|a| {
                a.len() <= *max && a.iter().all(|p| p.as_str().is_some_and(|s| !s.is_empty()))
            }),
            Rule::Object => v.is_object(),
            Rule::Url => v.as_str().is_some_and(url_ok),
            Rule::UrlOrEmpty => v.as_str().is_some_and(|s| s.is_empty() || url_ok(s)),
            Rule::Keys => v.as_object().is_some_and(|m| {
                m.iter().all(|(id, chords)| {
                    command_id_ok(id)
                        && chords.as_array().is_some_and(|a| {
                            a.len() <= MAX_CHORDS
                                && a.iter().all(|c| c.as_str().is_some_and(chord_ok))
                        })
                })
            }),
            Rule::Buttons => v.as_object().is_some_and(|m| {
                m.iter().all(|(b, id)| {
                    b.parse::<u8>().is_ok_and(|n| n < 32)
                        && id
                            .as_str()
                            .is_some_and(|s| s.is_empty() || command_id_ok(s))
                })
            }),
            Rule::Layout => v.as_object().is_some_and(|m| {
                m.is_empty()
                    || m.get("format")
                        .and_then(Value::as_u64)
                        .is_some_and(|f| f >= 1)
            }),
        };
        if ok {
            return Ok(());
        }
        let expected = match &self.rule {
            Rule::OneOf(allowed) => format!("one of {}", allowed.join(", ")),
            Rule::Bool => "true or false".to_owned(),
            Rule::Int(lo, hi) => format!("an integer from {lo} to {hi}"),
            Rule::Number(lo, hi) => format!("a number from {lo} to {hi}"),
            Rule::Length(max) => format!("a length such as \"10 um\", from 0 to {} mm", max * 1e3),
            Rule::Paths(max) => format!("a list of at most {max} paths"),
            Rule::Object => "a JSON object".to_owned(),
            Rule::Url => "an https:// URL (http:// only for this machine)".to_owned(),
            Rule::UrlOrEmpty => {
                "an https:// URL (http:// only for this machine), or \"\" for none".to_owned()
            }
            Rule::Keys => format!(
                "an object of command ids (`edit.undo`) to lists of at most {MAX_CHORDS} chords \
                 (`Mod+Shift+Z`: Mod, Ctrl, Alt and Shift, then one key)"
            ),
            Rule::Layout => "a JSON object with a whole format of at least 1, or {}".to_owned(),
            Rule::Buttons => {
                "an object of button numbers (0 to 31) to command ids (`view.fit`), \"\" to unbind"
                    .to_owned()
            }
        };
        Err(Error::new(
            Code::InvalidSetting,
            format!("{} must be {expected}", self.name),
        )
        .with("key", self.name)
        .with("value", v))
    }
}

/// The smallest and largest `ui.scale`.
pub const MIN_SCALE: f64 = 0.75;
pub const MAX_SCALE: f64 = 2.0;

/// The chord syntax, `ryu_session`'s (ryueda 3.C), here where `ui.keys`
/// has always been checked.
pub use ryu_session::chords::{
    MAX_CHORDS, MODIFIERS, NAMED_KEYS, chord_ok, command_id_ok, key_names,
};

/// The folder holding the user's preferences.
pub fn config_dir() -> Result<PathBuf> {
    prefs::config_dir::<Cad>()
}

/// The folder of per-project preference files, in the config folder.
pub const PROJECTS: &str = "projects";

/// Where the local preferences of the project at `root` live: named by
/// the BLAKE3 of its canonical path, as thumbnails are, so two paths to
/// one folder share one file.
pub fn local_path(root: &Path) -> Result<PathBuf> {
    let canonical = root
        .canonicalize()
        .map_or_else(|_| root.to_path_buf(), crate::doc::project::plain);
    let hash = blake3::hash(canonical.to_string_lossy().as_bytes());
    Ok(config_dir()?
        .join(PROJECTS)
        .join(format!("{}.json", hash.to_hex())))
}

/// The value of local preference `name` for the project at `root`, or
/// its default.
pub fn local(root: &Path, name: &str) -> Value {
    let k = key(name).expect("a known key");
    local_path(root)
        .and_then(Preferences::load_from)
        .ok()
        .and_then(|p| p.values.get(name).cloned())
        .unwrap_or_else(k.default)
}

/// Sets a local preference of the project at `root`.
pub fn set_local(root: &Path, name: &str, value: Value) -> Result<Value> {
    validate(name, &value, Some(Scope::Local))?;
    locked(|| {
        let mut prefs = Preferences::load_from(local_path(root)?)?;
        prefs.set(name, value)?;
        Ok(report(key(name)?, prefs.values.get(name)))
    })
}

/// The user's preferences as stored: only the keys set, and why the file
/// couldn't be used, if it couldn't.
pub type Preferences = prefs::Preferences<Cad>;

/// The `values` of a preferences file, keeping only known keys with valid
/// values.
pub fn parse(text: &str) -> core::result::Result<Map<String, Value>, String> {
    prefs::parse::<Cad>(text)
}

/// One setting as reported: its value, scope, and whether it is the
/// default.
fn report(k: &Key, value: Option<&Value>) -> Value {
    json!({
        "key": k.name,
        "scope": k.scope.as_str(),
        "value": value.cloned().unwrap_or_else(k.default),
        "default": value.is_none(),
        "about": k.about,
    })
}

/// The project's settings from its manifest: those it writes (a standard
/// left at its default isn't).
fn project_values(m: &Manifest) -> Map<String, Value> {
    let mut out: Map<String, Value> = [("default_unit".to_owned(), json!(m.default_unit))]
        .into_iter()
        .collect();
    if let Some(s) = m.drawing_standard {
        out.insert("drawing.standard".into(), json!(s.as_str()));
    }
    if let Some(t) = &m.thin_wall {
        out.insert("check.thin_wall".into(), json!(t));
    }
    out
}

/// The manifest with project setting `name` set to `value` (validated).
pub fn set_project(m: &Manifest, name: &str, value: &Value) -> Manifest {
    match name {
        "drawing.standard" => Manifest {
            drawing_standard: value
                .as_str()
                .and_then(crate::doc::drawing::Standard::parse)
                .filter(|s| *s != crate::doc::drawing::Standard::default()),
            ..m.clone()
        },
        "check.thin_wall" => {
            let text = length_text(value).expect("validated");
            let meters = crate::units::Quantity::parse(&text, m.default_unit)
                .expect("validated")
                .meters();
            // The default however written ("10 um" parses to an ulp under
            // 1e-5) writes nothing.
            let default = crate::doc::files::THIN_WALL;
            Manifest {
                thin_wall: ((meters - default).abs() > default * 1e-12).then_some(text),
                ..m.clone()
            }
        }
        _ => Manifest {
            default_unit: Unit::parse(value.as_str().expect("validated")).expect("validated"),
            ..m.clone()
        },
    }
}

/// `config.get`: one key, or every key of `scope` (both when `None`),
/// local keys at their defaults.
pub fn get(m: &Manifest, name: Option<&str>, scope: Option<Scope>) -> Result<Value> {
    get_in(m, None, name, scope)
}

/// `config.get` in the project at `root`, whose local preferences it
/// reads; without one, local keys read as their defaults.
pub fn get_in(
    m: &Manifest,
    root: Option<&Path>,
    name: Option<&str>,
    scope: Option<Scope>,
) -> Result<Value> {
    let prefs = Preferences::load()?;
    let local = match root {
        Some(r) => Some(Preferences::load_from(local_path(r)?)?),
        None => None,
    };
    let project = project_values(m);
    let value_of = |k: &Key| match k.scope {
        Scope::Project => project.get(k.name),
        Scope::User => prefs.values.get(k.name),
        Scope::Local => local.as_ref().and_then(|l| l.values.get(k.name)),
    };
    let warnings: Vec<String> = prefs
        .problem
        .iter()
        .chain(local.as_ref().and_then(|l| l.problem.as_ref()))
        .cloned()
        .collect();
    if let Some(name) = name {
        let k = key(name)?;
        if scope.is_some_and(|s| s != k.scope) {
            return Err(wrong_scope(k));
        }
        let mut v = report(k, value_of(k));
        v["warnings"] = json!(warnings);
        return Ok(v);
    }
    let settings: Vec<Value> = KEYS
        .iter()
        .filter(|k| scope.is_none_or(|s| s == k.scope))
        .map(|k| report(k, value_of(k)))
        .collect();
    Ok(json!({"settings": settings, "warnings": warnings}))
}

fn wrong_scope(k: &Key) -> Error {
    Error::new(
        Code::InvalidSetting,
        format!("{} is a {} setting", k.name, k.scope.as_str()),
    )
    .with("key", k.name)
    .with("scope", k.scope.as_str())
}

/// Checks `value` for `name` (in `scope`, if given) and returns its key's
/// scope.
pub fn validate(name: &str, value: &Value, scope: Option<Scope>) -> Result<Scope> {
    let k = key(name)?;
    if scope.is_some_and(|s| s != k.scope) {
        return Err(wrong_scope(k));
    }
    k.check(value)?;
    Ok(k.scope)
}

/// Project setting `name`'s `value` (already [`validate`]d) judged
/// against the manifest it goes into: a length's bare number is in the
/// project's unit, so its cap is judged in that unit (`check.thin_wall`:
/// 5 in a metre project is 5 m, refused). Only `config set` caps it; a
/// manifest written by hand is read as it says.
pub fn validate_project(m: &Manifest, name: &str, value: &Value) -> Result<()> {
    let k = key(name)?;
    let Rule::Length(max) = k.rule else {
        return Ok(());
    };
    let ok = length_text(value)
        .and_then(|t| crate::units::Quantity::parse(&t, m.default_unit).ok())
        .is_some_and(|q| q.dim() == crate::units::Dim::LENGTH && (0.0..=max).contains(&q.meters()));
    if ok {
        return Ok(());
    }
    Err(Error::new(
        Code::InvalidSetting,
        format!(
            "{} must be a length from 0 to {} mm; a bare number is in the project's unit ({})",
            k.name,
            max * 1e3,
            m.default_unit.as_str()
        ),
    )
    .with("key", k.name)
    .with("value", value)
    .with("unit", m.default_unit.as_str()))
}

/// Sets a user preference.
pub fn set_user(name: &str, value: Value) -> Result<Value> {
    validate(name, &value, Some(Scope::User))?;
    locked(|| {
        let mut prefs = Preferences::load()?;
        prefs.set(name, value)?;
        Ok(report(key(name)?, prefs.values.get(name)))
    })
}

/// `config.set` where no project was found (#834): a user preference is
/// set as anywhere else; a project or local setting is refused with the
/// lookup's own `project_not_found`, its message naming the scope.
pub fn set_without_project(
    not_found: Error,
    name: &str,
    value: Value,
    scope: Option<Scope>,
) -> Result<Value> {
    match validate(name, &value, scope)? {
        Scope::User => set_user(name, value),
        s => Err(needs_project(not_found, Some(name), s)),
    }
}

/// `config.get` where no project was found (#834): one user preference,
/// or all of them with `--user`. A project or local setting, or every
/// setting, needs the project.
pub fn get_without_project(
    not_found: Error,
    name: Option<&str>,
    scope: Option<Scope>,
) -> Result<Value> {
    let k = name.map(key).transpose()?;
    if let Some(k) = k
        && scope.is_some_and(|s| s != k.scope)
    {
        return Err(wrong_scope(k));
    }
    match k.map(|k| k.scope).or(scope) {
        Some(Scope::User) => {}
        Some(s) => return Err(needs_project(not_found, name, s)),
        None => {
            let message = format!(
                "project and local settings need a project ({}); \
                 `ryucad config get --user` reads the user's preferences anywhere",
                not_found.message
            );
            return Err(Error {
                message,
                ..not_found
            });
        }
    }
    let prefs = Preferences::load()?;
    let warnings: Vec<String> = prefs.problem.iter().cloned().collect();
    if let Some(k) = k {
        let mut v = report(k, prefs.values.get(k.name));
        v["warnings"] = json!(warnings);
        return Ok(v);
    }
    let settings: Vec<Value> = KEYS
        .iter()
        .filter(|k| k.scope == Scope::User)
        .map(|k| report(k, prefs.values.get(k.name)))
        .collect();
    Ok(json!({"settings": settings, "warnings": warnings}))
}

/// `not_found` with its message saying first what needed the project.
fn needs_project(not_found: Error, name: Option<&str>, scope: Scope) -> Error {
    let what = match name {
        Some(n) => format!("{n} is a {} setting and needs a project", scope.as_str()),
        None => format!("{} settings need a project", scope.as_str()),
    };
    let e = Error {
        message: format!("{what}: {}", not_found.message),
        ..not_found
    };
    let e = match name {
        Some(n) => e.with("key", n),
        None => e,
    };
    e.with("scope", scope.as_str())
}

/// Runs a read-modify-write of the preferences holding their lock: the
/// daemons of every project share the file.
fn locked<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    prefs::locked::<Cad, T>(f)
}

/// Puts the project at `root` first among the recent projects: a human
/// opened it in the app. A project pushed off the list takes its local
/// preferences with it, so their folder stays bounded (design 1087).
pub fn remember_project(root: &Path) -> Result<()> {
    locked(|| {
        let mut prefs = Preferences::load()?;
        let max = match key("app.recent_projects")?.rule {
            Rule::Paths(n) => n,
            _ => unreachable!("a list of paths"),
        };
        let root = root.to_string_lossy();
        let old: Vec<Value> = prefs
            .values
            .get("app.recent_projects")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut list = vec![json!(root)];
        list.extend(old.into_iter().filter(|p| p.as_str() != Some(&*root)));
        let gone = list.split_off(list.len().min(max));
        prefs.set("app.recent_projects", json!(list))?;
        for p in gone.iter().filter_map(Value::as_str) {
            if let Ok(f) = local_path(Path::new(p)) {
                // no session: a local preferences file in the user's config folder, never the project
                let _ = std::fs::remove_file(f);
            }
        }
        Ok(())
    })
}

/// The value of a user preference, or its default.
pub fn user(name: &str) -> Value {
    let k = key(name).expect("a known key");
    Preferences::load()
        .ok()
        .and_then(|p| p.values.get(name).cloned())
        .unwrap_or_else(k.default)
}

/// Refuses to write the project's own settings when the caller's view of
/// them is out of date; returns the revision they are at.
pub fn check_project_revision(root: &Path, expected: Option<&str>) -> Result<String> {
    check_revision_is(project_revision(root)?, expected)
}

/// Refuses with `conflict` unless the project's revision `rev` is
/// `expected`; gives the revision.
pub fn check_revision_is(rev: String, expected: Option<&str>) -> Result<String> {
    match expected {
        Some(e) if e != rev => Err(Error::new(
            Code::Conflict,
            format!("the project changed since revision {e}; read it again and retry"),
        )
        .with("expected", e)
        .with("actual", rev)),
        _ => Ok(rev),
    }
}

/// A project revision: a hash of the files that hold the project's own
/// settings, the manifest, ryupdm's settings, the material library, the
/// lock and the project's parameters if there are any. Each piece is
/// length-prefixed, and the optional ones are tagged.
pub fn project_revision(root: &Path) -> Result<String> {
    project_revision_from(&|name: &str| {
        let path = root.join(name);
        match std::fs::read(&path) {
            Ok(b) => Ok(Some(b)),
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && name != crate::doc::project::MANIFEST =>
            {
                Ok(None)
            }
            Err(e) => Err(Error::io(&path, &e)),
        }
    })
}

/// [`project_revision`] over files `read` gives (`None` for one there
/// isn't), by name relative to the project.
pub fn project_revision_from(read: &dyn Fn(&str) -> Result<Option<Vec<u8>>>) -> Result<String> {
    use crate::doc::materials::MATERIALS;
    use crate::doc::project::{MANIFEST, PDM_CONFIG};
    let mut h = blake3::Hasher::new();
    let mut piece = |bytes: &[u8]| {
        h.update(&(bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    piece(&read(MANIFEST)?.unwrap_or_default());
    if let Some(pdm) = read(PDM_CONFIG)? {
        piece(PDM_CONFIG.as_bytes());
        piece(&pdm);
    }
    if let Some(m) = read(MATERIALS)? {
        piece(MATERIALS.as_bytes());
        piece(&m);
    }
    if let Some(l) = read(crate::doc::lock::LOCK)? {
        piece(crate::doc::lock::LOCK.as_bytes());
        piece(&l);
    }
    if let Some(p) = read(crate::doc::project::PARAMETERS)? {
        piece(crate::doc::project::PROJECT_PARAMETERS_TAG.as_bytes());
        piece(&p);
    }
    // Only when there is one: other projects' revisions keep their bits.
    if let Some(l) = read(crate::doc::drawing_lint::DRAWING_LINT)? {
        piece(crate::doc::drawing_lint::DRAWING_LINT.as_bytes());
        piece(&l);
    }
    // Only when there is one: other projects' revisions keep their bits.
    if let Some(t) = read(crate::doc::hole_standards::HOLE_STANDARDS)? {
        piece(crate::doc::hole_standards::HOLE_STANDARDS.as_bytes());
        piece(&t);
    }
    Ok(h.finalize().to_hex()[..32].to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc::canonical;

    #[test]
    fn the_edit_budget_is_a_users_whole_number_of_units() {
        let k = key("edit.budget").unwrap();
        assert_eq!(k.scope, Scope::User);
        assert_eq!((k.default)(), json!(crate::tweak::DEFAULT_EDIT_BUDGET));
        assert!(k.check(&json!(1)).is_ok());
        assert!(k.check(&json!(0)).is_err());
        assert!(k.check(&json!("lots")).is_err());
        assert_eq!(
            crate::rebuild::Run::none().edit_budget,
            crate::tweak::DEFAULT_EDIT_BUDGET
        );
    }

    #[test]
    fn the_heal_budget_is_a_users_whole_number_of_units() {
        let k = key("heal.budget").unwrap();
        assert_eq!(k.scope, Scope::User);
        assert_eq!((k.default)(), json!(crate::import::DEFAULT_HEAL_BUDGET));
        assert!(k.check(&json!(1)).is_ok());
        assert!(k.check(&json!(0)).is_err());
        assert!(k.check(&json!("lots")).is_err());
    }

    #[test]
    fn the_remote_cache_is_a_url_or_none() {
        let k = key("cache.remote").unwrap();
        assert_eq!((k.default)(), json!(""));
        for ok in [
            "",
            "https://cache.example.com",
            "http://127.0.0.1:9000/team",
        ] {
            assert!(k.check(&json!(ok)).is_ok(), "{ok}");
        }
        for bad in ["http://cache.example.com", "ftp://x", " ", "https://"] {
            assert!(k.check(&json!(bad)).is_err(), "{bad}");
        }
        assert!(
            key("cache.remote_write")
                .unwrap()
                .check(&json!(false))
                .is_ok()
        );
        let t = key("cache.remote_timeout_ms").unwrap();
        assert_eq!((t.default)(), json!(2000));
        assert!(t.check(&json!(50)).is_err());
    }

    #[test]
    fn the_app_scales_and_takes_high_contrast() {
        let k = key("ui.scale").unwrap();
        assert_eq!((k.default)(), json!(1.0));
        assert_eq!(k.scope, Scope::User);
        for ok in [json!(0.75), json!(1), json!(1.25), json!(2.0)] {
            assert!(k.check(&ok).is_ok(), "{ok}");
        }
        for bad in [json!(0.5), json!(2.5), json!("1.5"), json!(null)] {
            let e = k.check(&bad).unwrap_err();
            assert_eq!(
                e.message, "ui.scale must be a number from 0.75 to 2",
                "{bad}"
            );
        }
        let k = key("ui.contrast").unwrap();
        assert_eq!((k.default)(), json!("normal"));
        for ok in ["normal", "high"] {
            assert!(k.check(&json!(ok)).is_ok(), "{ok}");
        }
        assert!(k.check(&json!("higher")).is_err());
    }

    #[test]
    fn camera_motion_animates_or_is_reduced() {
        let k = key("ui.motion").unwrap();
        assert_eq!((k.default)(), json!("animate"));
        assert_eq!(k.scope, Scope::User);
        for ok in ["animate", "reduce"] {
            assert!(k.check(&json!(ok)).is_ok(), "{ok}");
        }
        for bad in [json!("fast"), json!(true), json!("")] {
            assert!(k.check(&bad).is_err(), "{bad}");
        }
    }

    /// #812: following the agents' work is a person's choice, off until
    /// they choose it, the same in every window.
    #[test]
    fn rotation_is_free_about_the_centre_by_default() {
        for (name, default, ok, bad) in [
            (
                "ui.orbit",
                json!("free"),
                json!("turntable"),
                json!("tumble"),
            ),
            ("ui.orbit_up", json!("z"), json!("y"), json!("x")),
            (
                "ui.orbit_pivot",
                json!("centre"),
                json!("cursor"),
                json!("center"),
            ),
            ("ui.glide", json!(true), json!(false), json!("yes")),
        ] {
            let k = key(name).unwrap();
            assert_eq!((k.default)(), default, "{name}");
            assert_eq!(k.scope, Scope::User, "{name}");
            assert!(k.check(&ok).is_ok(), "{name}");
            assert_eq!(
                k.check(&bad).unwrap_err().code,
                Code::InvalidSetting,
                "{name}"
            );
        }
    }

    #[test]
    fn a_spacemouse_is_read_when_found_and_its_buttons_map_to_commands() {
        for (name, default, ok, bad) in [
            ("input.spacemouse", json!("auto"), json!("off"), json!("on")),
            ("input.spacemouse_speed", json!(1.0), json!(2.5), json!(20)),
            (
                "input.spacemouse_dominant",
                json!(false),
                json!(true),
                json!("yes"),
            ),
            (
                "input.spacemouse_lock",
                json!("none"),
                json!("rotation"),
                json!("both"),
            ),
            (
                "input.spacemouse_buttons",
                json!({}),
                json!({"1": "view.fit", "12": ""}),
                json!({"fit": "view.fit"}),
            ),
        ] {
            let k = key(name).unwrap();
            assert_eq!((k.default)(), default, "{name}");
            assert_eq!(k.scope, Scope::User, "{name}");
            assert!(k.check(&ok).is_ok(), "{name}");
            assert_eq!(
                k.check(&bad).unwrap_err().code,
                Code::InvalidSetting,
                "{name}"
            );
        }
        let k = key("input.spacemouse_buttons").unwrap();
        for bad in [
            json!({"32": "view.fit"}),
            json!({"1": "not an id!"}),
            json!({"1": 3}),
        ] {
            assert!(k.check(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn following_the_agents_work_is_off_by_default() {
        let k = key("view.follow_work").unwrap();
        assert_eq!((k.default)(), json!(false));
        assert_eq!(k.scope, Scope::User);
        assert!(k.check(&json!(true)).is_ok());
        for bad in [json!("on"), json!(1), json!(null)] {
            assert!(k.check(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn review_url_takes_https_or_loopback_http() {
        let k = key("review.url").unwrap();
        assert_eq!((k.default)(), json!("https://review.seiraiyu.com"));
        for ok in [
            "https://review.seiraiyu.com",
            "https://x.example/sub",
            "http://127.0.0.1:8080",
            "http://localhost",
            "http://[::1]:9",
        ] {
            assert!(k.check(&json!(ok)).is_ok(), "{ok}");
        }
        for bad in [
            "http://review.seiraiyu.com",
            "ftp://x",
            "https://",
            "review.seiraiyu.com",
            "https://a b",
            "http://localhost.evil.com",
            "https://u@x",
        ] {
            assert_eq!(
                k.check(&json!(bad)).unwrap_err().code,
                Code::InvalidSetting,
                "{bad}"
            );
        }
    }

    static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Runs `f` with the config folder set to a fresh temporary one.
    pub(crate) fn with_config<T>(f: impl FnOnce(&Path) -> T) -> T {
        let _g = ENV.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: tests that touch this variable hold ENV.
        unsafe { std::env::set_var(CONFIG_DIR_VAR, dir.path()) };
        let r = f(dir.path());
        unsafe { std::env::remove_var(CONFIG_DIR_VAR) };
        r
    }

    /// Without the variable, the unit tests' config folder is a private
    /// temporary one, never the user's (#406).
    #[test]
    fn unit_tests_never_reach_the_users_preferences() {
        let _g = ENV.lock().unwrap_or_else(|p| p.into_inner());
        assert!(std::env::var_os(CONFIG_DIR_VAR).is_none());
        let dir = config_dir().unwrap();
        assert!(dir.starts_with(std::env::temp_dir()), "{}", dir.display());
        assert_eq!(dir, config_dir().unwrap());
    }

    #[test]
    fn defaults_then_set_values() {
        with_config(|dir| {
            let v = get(&Manifest::new(Unit::Mm), Some("ui.theme"), None).unwrap();
            assert_eq!(
                (&v["value"], &v["default"]),
                (&json!("system"), &json!(true))
            );
            set_user("ui.theme", json!("dark")).unwrap();
            set_user("display.mesh_cache_mib", json!(512)).unwrap();
            let v = get(&Manifest::new(Unit::Mm), Some("ui.theme"), None).unwrap();
            assert_eq!(
                (&v["value"], &v["default"]),
                (&json!("dark"), &json!(false))
            );
            assert_eq!(user("display.mesh_cache_mib"), 512);
            let text = std::fs::read_to_string(dir.join(PREFERENCES)).unwrap();
            assert!(canonical::is_canonical(&text));
            let all = get(&Manifest::new(Unit::In), None, None).unwrap();
            assert_eq!(all["settings"][0]["value"], "in");
            assert_eq!(all["settings"].as_array().unwrap().len(), KEYS.len());
            let user_only = get(&Manifest::new(Unit::In), None, Some(Scope::User)).unwrap();
            assert_eq!(
                user_only["settings"].as_array().unwrap().len(),
                KEYS.len() - 4
            );
            // The drawing standard is the project's, ASME until it says
            // ISO, and setting it back to ASME writes nothing.
            let m = Manifest::new(Unit::Mm);
            let v = get(&m, Some("drawing.standard"), None).unwrap();
            assert_eq!((&v["value"], &v["default"]), (&json!("asme"), &json!(true)));
            let iso = set_project(&m, "drawing.standard", &json!("iso"));
            assert_eq!(iso.to_json()["drawing_standard"], "iso");
            assert_eq!(iso.to_json()["format"], 4);
            let back = set_project(&iso, "drawing.standard", &json!("asme"));
            assert_eq!(back, m);
            assert_eq!(
                validate("drawing.standard", &json!("din"), None)
                    .unwrap_err()
                    .code,
                Code::InvalidSetting
            );
            // The thin-wall threshold is the project's, 10 µm until set,
            // and setting it back to 10 µm writes nothing (#1293).
            let v = get(&m, Some("check.thin_wall"), None).unwrap();
            assert_eq!(
                (&v["value"], &v["default"]),
                (&json!("10 um"), &json!(true))
            );
            validate("check.thin_wall", &json!("20 um"), None).unwrap();
            validate("check.thin_wall", &json!(0), None).unwrap();
            let twenty = set_project(&m, "check.thin_wall", &json!("20 um"));
            assert_eq!(twenty.to_json()["check_thin_wall"], "20 um");
            assert!((twenty.thin_wall() - 20e-6).abs() < 1e-18);
            let off = set_project(&m, "check.thin_wall", &json!(0));
            assert_eq!(off.thin_wall(), 0.0);
            assert_eq!(set_project(&twenty, "check.thin_wall", &json!("10 um")), m);
            // A bare number is in the project's unit, so its cap is judged
            // there: 5 in a metre project is 5 m, in an inch one 127 mm.
            for unit in [Unit::M, Unit::In] {
                let e = validate_project(&Manifest::new(unit), "check.thin_wall", &json!(5))
                    .unwrap_err();
                assert_eq!(e.code, Code::InvalidSetting, "{unit:?}");
            }
            validate_project(&Manifest::new(Unit::M), "check.thin_wall", &json!(0.000_02)).unwrap();
            validate_project(&Manifest::new(Unit::M), "check.thin_wall", &json!("5 mm")).unwrap();
            validate_project(&m, "check.thin_wall", &json!(5)).unwrap();
            for bad in [json!("3 deg"), json!("-1 um"), json!("2 m"), json!(true)] {
                assert_eq!(
                    validate("check.thin_wall", &bad, None).unwrap_err().code,
                    Code::InvalidSetting,
                    "{bad}"
                );
            }
        });
    }

    #[test]
    fn a_project_off_the_recent_list_loses_its_local_preferences() {
        with_config(|_| {
            let dirs: Vec<tempfile::TempDir> =
                (0..21).map(|_| tempfile::tempdir().unwrap()).collect();
            let tree = json!({"format": 1, "open": {"part:p": false}});
            for d in &dirs {
                let root = d.path().canonicalize().unwrap();
                set_local(&root, "ui.tree", tree.clone()).unwrap();
                remember_project(&root).unwrap();
            }
            // Twenty are kept: the first fell off, and its file went.
            let first = dirs[0].path().canonicalize().unwrap();
            assert!(!local_path(&first).unwrap().exists());
            assert_eq!(local(&first, "ui.tree"), json!({}));
            let last = dirs[20].path().canonicalize().unwrap();
            assert_eq!(local(&last, "ui.tree"), tree);
            assert_eq!(user("app.recent_projects").as_array().unwrap().len(), 20);
        });
    }

    #[test]
    fn local_preferences_live_in_a_file_per_project() {
        with_config(|dir| {
            let a = tempfile::tempdir().unwrap();
            let b = tempfile::tempdir().unwrap();
            let m = Manifest::new(Unit::Mm);
            let tree = json!({"format": 1, "open": {"part:p": true}});
            set_local(a.path(), "ui.tree", tree.clone()).unwrap();
            assert_eq!(local(a.path(), "ui.tree"), tree);
            assert_eq!(local(b.path(), "ui.tree"), json!({}));
            // A file of its own in the config folder: never the
            // preferences file, never the project.
            let file = local_path(a.path()).unwrap();
            assert!(file.starts_with(dir.join(PROJECTS)), "{}", file.display());
            assert!(canonical::is_canonical(
                &std::fs::read_to_string(&file).unwrap()
            ));
            assert!(!dir.join(PREFERENCES).exists());
            assert!(std::fs::read_dir(a.path()).unwrap().next().is_none());
            // Two paths to one folder share it.
            let dotted = a.path().join(".");
            assert_eq!(local_path(&dotted).unwrap(), file);
            // config.get reads it in its project; elsewhere, the default.
            let v = get_in(&m, Some(a.path()), Some("ui.tree"), None).unwrap();
            assert_eq!(
                (&v["value"], &v["scope"], &v["default"]),
                (&tree, &json!("local"), &json!(false))
            );
            assert_eq!(
                get(&m, Some("ui.tree"), None).unwrap()["default"],
                json!(true)
            );
            let only = get_in(&m, Some(a.path()), None, Some(Scope::Local)).unwrap();
            assert_eq!(only["settings"].as_array().unwrap().len(), 1);
            // Scopes are kept apart both ways.
            assert_eq!(
                set_user("ui.tree", tree.clone()).unwrap_err().code,
                Code::InvalidSetting
            );
            assert_eq!(
                validate("ui.theme", &json!("dark"), Some(Scope::Local))
                    .unwrap_err()
                    .code,
                Code::InvalidSetting
            );
            assert_eq!(Scope::parse("local").unwrap(), Scope::Local);
            assert_eq!(Scope::Local.as_str(), "local");
            // Set back to its default, the key leaves the file.
            set_local(a.path(), "ui.tree", json!({})).unwrap();
            assert!(!std::fs::read_to_string(&file).unwrap().contains("ui.tree"));
        });
    }

    #[test]
    fn a_scale_of_1_is_the_default_and_leaves_the_file() {
        with_config(|dir| {
            set_user("ui.scale", json!(2)).unwrap();
            set_user("ui.scale", json!(1)).unwrap();
            let v = get(&Manifest::new(Unit::Mm), Some("ui.scale"), None).unwrap();
            assert_eq!(v["default"], json!(true), "{v}");
            let text = std::fs::read_to_string(dir.join(PREFERENCES)).unwrap();
            assert!(!text.contains("ui.scale"), "{text}");
        });
    }

    #[test]
    fn daemons_writing_at_once_lose_nothing() {
        with_config(|_| {
            let roots: Vec<String> = (0..8).map(|i| format!("/projects/{i}")).collect();
            std::thread::scope(|s| {
                for r in &roots {
                    s.spawn(move || remember_project(Path::new(r)).unwrap());
                }
                s.spawn(|| set_user("ui.theme", json!("dark")).unwrap());
            });
            let list = user("app.recent_projects");
            for r in &roots {
                assert!(
                    list.as_array().unwrap().contains(&json!(r)),
                    "{r} in {list}"
                );
            }
            assert_eq!(user("ui.theme"), "dark");
            remember_project(Path::new("/projects/3")).unwrap();
            assert_eq!(user("app.recent_projects")[0], "/projects/3");
            assert_eq!(user("app.recent_projects").as_array().unwrap().len(), 8);
        });
    }

    #[test]
    fn the_schema_is_enforced() {
        with_config(|_| {
            let e = set_user("ui.colour", json!("x")).unwrap_err();
            assert_eq!(e.code, Code::UnknownSetting);
            for (k, v) in [
                ("ui.theme", json!("neon")),
                ("display.edges", json!("yes")),
                ("daemon.poll_ms", json!(10)),
                ("app.recent_projects", json!([""])),
                ("app.window", json!([])),
                ("default_unit", json!("mm")),
            ] {
                assert_eq!(
                    set_user(k, v).unwrap_err().code,
                    Code::InvalidSetting,
                    "{k}"
                );
            }
            assert_eq!(
                validate("default_unit", &json!("parsec"), None)
                    .unwrap_err()
                    .code,
                Code::InvalidSetting
            );
            assert_eq!(
                validate("default_unit", &json!("in"), None).unwrap(),
                Scope::Project
            );
        });
    }

    #[test]
    fn chords_and_command_ids() {
        for ok in [
            "Mod+K",
            "Mod+Shift+Z",
            "F",
            "1",
            "Shift+F6",
            "Ctrl+Alt+Delete",
            "Space",
            "F24",
        ] {
            assert!(chord_ok(ok), "{ok}");
        }
        for bad in [
            "",
            "Mod+",
            "+K",
            "Mod+Mod+K",
            "Mod+Ctrl+K",
            "Hyper+K",
            "k",
            "Mod+k",
            "F25",
            "Shift",
            "Mod+Shift",
        ] {
            assert!(!chord_ok(bad), "{bad}");
        }
        for ok in [
            "edit.undo",
            "view.front_top_right",
            "view.panel.activity",
            "measure.tool",
        ] {
            assert!(command_id_ok(ok), "{ok}");
        }
        for bad in [
            "undo",
            "Edit.undo",
            "edit.",
            ".undo",
            "edit.1x",
            "edit.un-do",
        ] {
            assert!(!command_id_ok(bad), "{bad}");
        }
    }

    #[test]
    fn keys_and_layouts_are_preferences() {
        with_config(|_| {
            assert_eq!(user("ui.keys"), json!({}));
            set_user(
                "ui.keys",
                json!({"edit.undo": ["Mod+Z", "Alt+Backspace"], "view.fit": []}),
            )
            .unwrap();
            assert_eq!(user("ui.keys")["view.fit"], json!([]));
            set_user(
                "ui.layout",
                json!({"format": 1, "root": {"tile": "viewport"}}),
            )
            .unwrap();
            set_user("ui.layout", json!({"format": 7, "anything": true})).unwrap();
            for (k, v) in [
                ("ui.keys", json!({"edit.undo": "Mod+Z"})),
                ("ui.keys", json!({"edit.undo": ["Mod+Zed"]})),
                ("ui.keys", json!({"undo": ["Mod+Z"]})),
                ("ui.keys", json!([])),
                ("ui.layout", json!({"root": {}})),
                ("ui.layout", json!({"format": 0})),
            ] {
                assert_eq!(
                    set_user(k, v).unwrap_err().code,
                    Code::InvalidSetting,
                    "{k}"
                );
            }
        });
    }

    #[test]
    fn the_project_revision_covers_ryupdm_settings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(crate::doc::project::MANIFEST), "{}").unwrap();
        let r0 = project_revision(root).unwrap();
        std::fs::write(root.join(crate::doc::project::PDM_CONFIG), "{}").unwrap();
        let r1 = project_revision(root).unwrap();
        assert_ne!(r1, r0);
        std::fs::write(root.join(crate::doc::project::PDM_CONFIG), "{ }").unwrap();
        assert_ne!(project_revision(root).unwrap(), r1);
        std::fs::remove_file(root.join(crate::doc::project::MANIFEST)).unwrap();
        assert_eq!(project_revision(root).unwrap_err().code, Code::Io);
    }

    #[test]
    fn the_project_revision_covers_the_hole_standards() {
        use crate::doc::hole_standards::HOLE_STANDARDS;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(crate::doc::project::MANIFEST), "{}").unwrap();
        let before = project_revision(root).unwrap();
        std::fs::write(root.join(HOLE_STANDARDS), "{}").unwrap();
        assert_ne!(project_revision(root).unwrap(), before);
    }

    #[test]
    fn the_project_revision_covers_the_material_library() {
        use crate::doc::materials::MATERIALS;
        use crate::doc::project::{MANIFEST, PDM_CONFIG};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(MANIFEST), "{}").unwrap();
        let r0 = project_revision(root).unwrap();
        std::fs::write(root.join(MATERIALS), "{}").unwrap();
        let r1 = project_revision(root).unwrap();
        assert_ne!(r1, r0);
        // Tagged: the same bytes as ryupdm's settings hash otherwise.
        std::fs::remove_file(root.join(MATERIALS)).unwrap();
        std::fs::write(root.join(PDM_CONFIG), "{}").unwrap();
        assert_ne!(project_revision(root).unwrap(), r1);
    }

    #[test]
    fn the_project_revision_covers_the_projects_parameters() {
        use crate::doc::materials::MATERIALS;
        use crate::doc::project::{MANIFEST, PARAMETERS};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(MANIFEST), "{}").unwrap();
        let r0 = project_revision(root).unwrap();
        std::fs::write(root.join(PARAMETERS), "{}").unwrap();
        let r1 = project_revision(root).unwrap();
        assert_ne!(r1, r0);
        // Tagged: the same bytes as the material library hash otherwise.
        std::fs::remove_file(root.join(PARAMETERS)).unwrap();
        std::fs::write(root.join(MATERIALS), "{}").unwrap();
        assert_ne!(project_revision(root).unwrap(), r1);
    }

    #[test]
    fn the_viewports_overlays_are_preferences() {
        for (key, default) in [
            ("display.nav_cube", true),
            ("display.triad", true),
            ("display.origin", false),
            ("display.datums", true),
            ("display.threads", true),
            ("display.annotations", true),
            ("display.assumptions", true),
        ] {
            assert_eq!(scope_of(key).unwrap(), Scope::User, "{key}");
            assert_eq!(<Cad as Schema>::default_of(key), Some(json!(default)));
            assert!(<Cad as Schema>::accepts(key, &json!(!default)));
            assert!(!<Cad as Schema>::accepts(key, &json!("yes")));
        }
    }

    #[test]
    fn a_bad_file_is_reported_and_kept() {
        with_config(|dir| {
            let path = dir.join(PREFERENCES);
            std::fs::write(&path, "{not json").unwrap();
            let v = get(&Manifest::new(Unit::Mm), Some("ui.theme"), None).unwrap();
            assert_eq!(v["value"], "system");
            assert!(
                v["warnings"][0]
                    .as_str()
                    .unwrap()
                    .contains("using defaults")
            );
            set_user("ui.theme", json!("light")).unwrap();
            assert_eq!(
                std::fs::read_to_string(dir.join("preferences.json.bak")).unwrap(),
                "{not json"
            );
            assert_eq!(user("ui.theme"), "light");
            // A newer format is not ours to read.
            std::fs::write(
                &path,
                r#"{"format":2,"kind":"ryucad.preferences","values":{}}"#,
            )
            .unwrap();
            let v = get(&Manifest::new(Unit::Mm), None, None).unwrap();
            assert!(v["warnings"][0].as_str().unwrap().contains("newer"));
        });
    }

    #[test]
    fn the_catalogue_age_is_a_users_setting_in_seconds() {
        let k = key("components.max_age").unwrap();
        assert!(matches!(k.scope, Scope::User));
        assert_eq!((k.default)(), json!(2_592_000));
        assert!(matches!(k.rule, Rule::Int(3_600, 31_536_000)));
    }
}
