//! ryueda: electronics CAD for agents to drive. A project is a folder of
//! canonical JSON files in Git: a component library and a design's
//! connectivity. The CLI and the project's daemon answer the same
//! requests, over `ryu-session`'s plumbing, as ryucad's do.
//!
//! It depends on no kernel and on nothing of ryucad's: the file
//! vocabulary is `ryu-doc`'s, the daemon's plumbing `ryu-session`'s.

pub use ryu_doc::{canonical, error, expr, id, source, units};

/// The version of the shape of the JSON that the hosted review service
/// reads (design 667): `check`, `diff`, `merge status`, `release list`,
/// `lib uses`, `lib update`, `scene`, `render`, `resolve` and `git
/// attributes` say it as `"schema"`; `bom`, `bom diff`, `where-used` and
/// `release check` give ryupdm's, by the same rule. Adding a field or a
/// code doesn't change it; changing or removing one does. `version`
/// answers it as `schema_outputs`, so a tool can ask once.
///
/// 2: `merge status`'s `already_failing` grouped by code (ryueda 22.A).
/// 3: `check` answers its report with `passed`, not as `check_failed`
/// (ryueda 22.F); the CLI still exits 1 when it doesn't pass.
pub const OUTPUT_SCHEMA: u64 = 3;

pub mod activity;
pub mod altium;
pub mod anchor;
pub mod annotate;
pub mod batch;
pub mod board;
pub mod browse;
pub mod busname;
pub mod cascade;
pub mod checks;
pub mod clash;
pub mod client;
pub mod comment;
pub mod compare;
pub mod config;
pub mod conn;
pub mod coord;
pub mod correct;
pub mod daemon;
pub mod design;
pub mod diff;
pub mod distributors;
pub mod doc;
pub mod doctor;
pub mod dreview;
pub mod drivers;
pub mod duplicate;
pub mod edif;
pub mod edit;
pub mod erc;
pub mod fault;
pub mod footprint;
pub mod fpedit;
pub mod fplint;
pub mod git;
pub mod guard;
pub mod harness;
pub mod harnesscmd;
pub mod import;
pub mod input;
pub mod ipc2581;
pub mod kicad;
pub mod kicadlib;
pub mod kicadpins;
pub mod libcmd;
pub mod libcomp;
pub mod libdeps;
pub mod libimport;
pub mod library;
pub mod lint;
pub mod merge;
pub mod mesher;
pub mod name;
pub mod net;
pub mod netlist;
pub mod netref;
pub mod notify;
pub mod output;
pub mod partcmd;
pub mod partmake;
pub mod parts;
pub mod pdf;
pub mod pdm;
pub mod pin;
pub mod pintable;
pub mod pmap;
pub mod profile;
pub mod project;
pub mod props;
pub mod proto;
pub mod query;
pub mod querytext;
pub mod refs;
pub mod rekey;
pub(crate) mod rerun;
pub mod review;
pub mod rulecmd;
pub mod rulelang;
pub mod scene;
pub mod schem;
pub mod schema;
pub mod schemcmd;
pub mod select;
pub mod server;
pub mod session;
pub mod si;
pub mod sim;
pub mod skills;
pub mod sourcing;
pub mod standards;
pub mod style;
pub mod stylelint;
pub mod supply;
pub mod symbol;
pub mod symlint;
pub mod template;
pub mod textconv;
pub mod title_block;
pub mod title_cmd;
pub mod topcmd;
pub mod validate;
pub mod view;
pub mod vocab;
pub mod write;

/// ryueda as a product of `ryu-session`: its daemons, clients and live
/// sessions are that crate's, named for ryueda by this marker.
pub struct Eda;

impl ryu_session::Product for Eda {
    const NAME: &'static str = "ryueda";
    const RUNTIME_DIR_VAR: &'static str = "RYUEDA_RUNTIME_DIR";
    /// STEP models a footprint shows: committed by their bytes.
    const BULKY: &'static [&'static str] = &["library/models/"];
    /// Participants point at objects by reference path
    /// (`lib/self/symbol/r`); ryueda uses selections from stage 3.
    type Target = String;
    /// What a participant shows besides its selection: its compare (plan
    /// 4.B), and its sheet, layer and camera (plan 3.B).
    type View = view::View;
    /// The revisions subscribers were last told of.
    type Seen = notify::Seen;
    type Topic = notify::Topic;

    fn view_json(v: &view::View, into: &mut serde_json::Map<String, serde_json::Value>) {
        into.insert("compare".into(), serde_json::json!(v.compare));
        if let serde_json::Value::Object(shown) = view::to_json(v) {
            into.extend(shown);
        }
    }
}

/// Every preference `ryueda config` knows, in the order `get` lists them
/// (#1077): the keys [`Schema::accepts`](ryu_session::prefs::Schema::accepts)
/// takes.
pub const PREFERENCE_KEYS: &[&str] = &[
    "daemon.poll_ms",
    "parts.max_age",
    "pdm.dependents",
    "review.url",
    "ui.theme",
    "ui.style",
    "ui.contrast",
    "ui.notify",
    "ui.layout",
    "ui.keys",
    "app.window",
    "ui.flash_changes",
    "ui.follow_shows",
    "ui.board_layers",
    "ui.select_filter",
    "ui.recent_queries",
    "lint.rules",
];

/// The kinds the window's selection filter names (ryueda 19.C): a
/// board's pickable owners, and a sheet's in the query's words.
pub const FILTER_BOARD: &[&str] = &[
    "part", "pad", "track", "via", "pour", "hole", "drawing", "keepout", "outline",
];
pub const FILTER_SHEET: &[&str] = &[
    "part", "pin", "wire", "label", "port", "rail", "bus", "sheet", "region", "note",
];
/// How many recent queries the window keeps.
pub const RECENT_QUERIES: usize = 20;

impl ryu_session::prefs::Schema for Eda {
    const CONFIG_DIR_VAR: &'static str = "RYUEDA_CONFIG_DIR";

    /// How often a watched daemon checks the files, how long a catalogue
    /// serves, the folders where-used searches, the hosted review service
    /// `ryueda review` talks to, and the window's keys (plan 3.D): `ui.*`
    /// and `app.window`, which only the app reads.
    fn accepts(name: &str, value: &serde_json::Value) -> bool {
        let one_of = |words: &[&str]| value.as_str().is_some_and(|s| words.contains(&s));
        match name {
            "daemon.poll_ms" => value.as_u64().is_some_and(|n| (10..=10_000).contains(&n)),
            // Seconds a downloaded catalogue serves before searches warn:
            // an hour to a year.
            "parts.max_age" => value
                .as_u64()
                .is_some_and(|n| (3_600..=365 * 86_400).contains(&n)),
            // Folders where-used searches for other checkouts (design 629).
            "pdm.dependents" => value
                .as_array()
                .is_some_and(|a| a.iter().all(serde_json::Value::is_string)),
            // The hosted review service `ryueda review` talks to (design 667).
            "review.url" => value.as_str().is_some_and(ryu_review::url_ok),
            "ui.theme" => one_of(&["system", "light", "dark"]),
            "ui.style" => one_of(&["drafting", "graphite", "studio"]),
            "ui.contrast" => one_of(&["normal", "high"]),
            "ui.notify" => one_of(&["all", "errors", "off"]),
            "ui.layout" | "ui.keys" | "app.window" => value.is_object(),
            "ui.flash_changes" | "ui.follow_shows" => value.is_boolean(),
            // A person's look per board layer, by name or kind (ryueda
            // 19.B): `{"copper.in1": {"colour": "#5ab45a", "alpha": 128,
            // "outlined": true}}`.
            "ui.board_layers" => value.as_object().is_some_and(|m| {
                m.values().all(|look| {
                    look.as_object().is_some_and(|l| {
                        l.iter().all(|(k, v)| match k.as_str() {
                            "colour" => v.as_str().is_some_and(|c| {
                                c.len() == 7
                                    && c.starts_with('#')
                                    && c[1..].chars().all(|x| x.is_ascii_hexdigit())
                            }),
                            "alpha" => v.as_u64().is_some_and(|a| a <= 255),
                            "outlined" => v.is_boolean(),
                            _ => false,
                        })
                    })
                })
            }),
            // The kinds a click, hover or box picks, per canvas; a canvas
            // left out picks every kind (ryueda 19.C).
            "ui.select_filter" => value.as_object().is_some_and(|m| {
                m.iter().all(|(k, v)| {
                    let words = match k.as_str() {
                        "board" => FILTER_BOARD,
                        "sheet" => FILTER_SHEET,
                        _ => return false,
                    };
                    v.as_array().is_some_and(|a| {
                        a.iter()
                            .all(|w| w.as_str().is_some_and(|w| words.contains(&w)))
                    })
                })
            }),
            "ui.recent_queries" => value.as_array().is_some_and(|a| {
                a.len() <= RECENT_QUERIES
                    && a.iter()
                        .all(|q| q.as_str().is_some_and(|q| !q.is_empty() && q.len() <= 1000))
            }),
            // A person's own schematic rules (ryueda 18.D), by ID, each a
            // rule file's fields but `kind`, `format` and `id`; judged as
            // they're loaded, so a bad one is a fault, never a refusal here.
            "lint.rules" => value
                .as_object()
                .is_some_and(|m| m.values().all(serde_json::Value::is_object)),
            _ => false,
        }
    }

    fn default_of(name: &str) -> Option<serde_json::Value> {
        use serde_json::json;
        match name {
            "daemon.poll_ms" => Some(json!(250)),
            "parts.max_age" => Some(json!(crate::parts::MAX_AGE)),
            "ui.theme" => Some(json!("system")),
            "ui.style" => Some(json!("drafting")),
            "ui.contrast" => Some(json!("normal")),
            "ui.notify" => Some(json!("all")),
            "ui.layout" | "ui.keys" | "lint.rules" => Some(json!({})),
            "ui.flash_changes" | "ui.follow_shows" => Some(json!(true)),
            "ui.board_layers" => Some(json!({})),
            "ui.select_filter" => Some(json!({})),
            "ui.recent_queries" => Some(json!([])),
            "pdm.dependents" => Some(json!([])),
            "review.url" => Some(json!(ryu_review::DEFAULT_URL)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod prefs_tests {
    use ryu_session::prefs::Schema;
    use serde_json::json;

    #[test]
    fn review_url_is_an_https_url_or_this_machine() {
        assert!(crate::Eda::accepts(
            "review.url",
            &json!("https://review.example.com")
        ));
        assert!(crate::Eda::accepts(
            "review.url",
            &json!("http://127.0.0.1:9")
        ));
        assert!(!crate::Eda::accepts(
            "review.url",
            &json!("http://example.com")
        ));
        assert!(!crate::Eda::accepts("review.url", &json!(3)));
        assert_eq!(
            crate::Eda::default_of("review.url"),
            Some(json!(ryu_review::DEFAULT_URL))
        );
    }

    #[test]
    fn the_window_s_preferences_are_accepted_with_their_defaults() {
        for (k, v) in [
            ("ui.theme", json!("dark")),
            ("ui.style", json!("graphite")),
            ("ui.contrast", json!("high")),
            ("ui.layout", json!({"format": 1})),
            ("ui.keys", json!({"view.fit": ["F"]})),
            ("ui.notify", json!("errors")),
            ("ui.flash_changes", json!(false)),
            ("ui.follow_shows", json!(false)),
            ("app.window", json!({"size": [1280, 800]})),
            (
                "ui.select_filter",
                json!({"board": ["track", "via"], "sheet": ["part", "pin"]}),
            ),
            ("ui.recent_queries", json!(["kind=via net=GND", "tag=dnp"])),
            (
                "ui.board_layers",
                json!({"copper.in1": {"colour": "#5ab45a", "alpha": 128, "outlined": true},
                       "silk": {"alpha": 0}}),
            ),
        ] {
            assert!(super::Eda::accepts(k, &v), "{k}");
        }
        // A layer's look is a colour, an alpha and whether pours are
        // outlined, nothing else (ryueda 19.B).
        for bad in [
            json!({"copper.top": {"colour": "red"}}),
            json!({"copper.top": {"alpha": 300}}),
            json!({"copper.top": {"outlined": "yes"}}),
            json!({"copper.top": {"width": 2}}),
            json!({"copper.top": 3}),
            json!([]),
        ] {
            assert!(!super::Eda::accepts("ui.board_layers", &bad), "{bad}");
        }
        assert_eq!(super::Eda::default_of("ui.board_layers"), Some(json!({})));
        // The filter names kinds the window picks, nothing else (ryueda 19.C).
        for bad in [
            json!({"board": ["teapot"]}),
            json!({"sheet": ["via"]}),
            json!({"board": "track"}),
            json!({"layers": []}),
        ] {
            assert!(!super::Eda::accepts("ui.select_filter", &bad), "{bad}");
        }
        assert!(!super::Eda::accepts("ui.recent_queries", &json!([1])));
        assert!(!super::Eda::accepts(
            "ui.recent_queries",
            &json!(vec!["q"; 21])
        ));
        assert_eq!(super::Eda::default_of("ui.select_filter"), Some(json!({})));
        assert_eq!(super::Eda::default_of("ui.recent_queries"), Some(json!([])));
        assert!(!super::Eda::accepts("ui.theme", &json!("blue")));
        assert!(!super::Eda::accepts("ui.flash_changes", &json!("yes")));
        assert_eq!(super::Eda::default_of("ui.theme"), Some(json!("system")));
        assert_eq!(
            super::Eda::default_of("ui.flash_changes"),
            Some(json!(true))
        );
    }
}
