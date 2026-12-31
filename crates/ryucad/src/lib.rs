//! ryucad: the application on top of ryukei. Projects of feature files,
//! deterministic rebuild, the agent CLI and the session daemon.

// The file format and its vocabulary live in ryucad-doc, under the same
// paths, so ryupdm can read projects without the rest of ryucad.
pub use ryucad_doc::{doc, error, expr, units};

// The CLI (`cli.rs`) names this crate `ryucad::…`, as it did while it was
// the binary's own module; this keeps those paths (ryucad 27.A).
extern crate self as ryucad;

/// The version of the shape of the JSON that `check`, `diff`, `inspect`,
/// `release list` and `mesh` give (`"schema"` in each); `bom`, `bom diff`
/// and `where-used` give ryupdm's ([`ryupdm::bom::SCHEMA`]), by the same
/// rule. Adding a field or a code doesn't change it; changing or removing
/// one does. Other tools, the hosted review service among them, read
/// these.
pub const OUTPUT_SCHEMA: u64 = 1;

/// ryucad as a product of `ryu-session`: its daemons, clients and live
/// sessions are that crate's, named for ryucad by this marker
/// ([`endpoint::Endpoint`] is `ryu_session::endpoint::Endpoint<Cad>`).
pub struct Cad;

impl ryu_session::Product for Cad {
    const NAME: &'static str = "ryucad";
    const RUNTIME_DIR_VAR: &'static str = "RYUCAD_RUNTIME_DIR";
    /// Imported STEP files: a re-import holds both versions.
    const BULKY: &'static [&'static str] = &["imports/"];
    type Target = entity::EntityRef;
    type View = live::View;
    type Seen = live::Seen;
    type Topic = notify::Topic;

    fn view_json(view: &live::View, into: &mut serde_json::Map<String, serde_json::Value>) {
        use serde_json::json;
        into.insert("camera".into(), json!(view.camera));
        into.insert(
            "compare".into(),
            json!(view.compare.as_ref().map(|rev| json!({ "rev": rev }))),
        );
        into.insert("focus".into(), json!(view.focus));
        into.insert("focus_by".into(), json!(view.focus_by));
        into.insert("hidden".into(), json!(view.hidden));
        into.insert("xray".into(), json!(view.xray));
        into.insert("see_through".into(), json!(view.see_through));
        into.insert("sections".into(), json!(view.sections));
        into.insert("explode".into(), json!(view.explode));
        into.insert("motion".into(), json!(view.motion));
        into.insert("mode".into(), json!(view.mode));
        into.insert("following".into(), json!(view.following));
        into.insert("orbit_about".into(), json!(view.orbit_about));
        into.insert("measure".into(), json!(view.measure));
    }

    /// Whoever leaves, a window following them stops (#812).
    fn left(view: &mut live::View, gone: &str) {
        if view.following.as_deref() == Some(gone) {
            view.following = None;
        }
    }
}

pub mod activity;
pub mod along;
pub mod annotation;
pub mod appearance;
pub mod assembly;
pub mod assume;
pub mod batch;
#[cfg(feature = "bench")]
pub mod bench;
pub mod blends;
pub mod body;
pub mod bom;
pub mod branch;
pub mod budget;
pub mod cache;
pub mod cancel;
pub mod check;
pub mod clearance;
pub mod cli;
pub mod client;
pub mod component;
pub mod components;
pub mod config;
pub mod connector;
pub mod daemon;
pub mod datum;
pub mod dependents;
pub mod deps;
pub mod diff;
pub mod doctor;
pub mod drawing;
pub mod drivers;
pub mod endpoint;
pub mod entity;
pub mod envelope;
pub mod equations;
pub mod explode;
pub mod export;
pub mod fasteners;
pub mod feature;
pub mod field;
pub mod file_props;
pub mod file_styles;
pub mod form;
pub mod geometry;
pub mod git;
pub mod graph;
mod growing;
pub mod hole;
pub mod holes;
pub mod import;
pub mod insert;
pub mod inspect;
pub mod interference;
pub mod kind;
mod lanes;
pub mod live;
pub mod loft;
mod making;
pub mod manufacture;
pub mod mass;
pub mod mate;
pub mod materials;
pub mod measure;
pub mod measures;
pub mod merge;
pub mod mesh;
pub mod mfg;
pub(crate) mod missing;
pub mod motion;
pub mod no_effect;
pub mod notify;
pub mod package;
pub mod param;
pub mod part;
pub mod path;
pub mod pattern;
pub mod pcba;
pub mod pdm;
pub mod places;
pub mod playback;
pub mod process;
pub mod profile;
pub mod proto;
pub mod query;
pub mod rebuild;
pub mod redline;
pub mod reference;
pub mod release;
pub mod render;
pub mod renumber;
pub mod review;
pub mod save;
pub mod scene;
pub mod section;
pub mod server;
pub mod session;
pub mod sheet_metal;
pub mod sketch;
pub mod sketch_view;
pub mod skills;
pub mod solid;
pub mod standards;
pub mod stdio;
pub mod step_mesh;
pub mod surface;
pub mod sweep_view;
#[cfg(test)]
pub(crate) mod testing;
pub mod text;
pub mod thread;
pub mod transfer;
pub mod tweak;
pub(crate) mod uses;
pub mod validate;
pub mod view;
pub mod views;
pub mod visibility;
pub mod work;
pub mod worktree;
