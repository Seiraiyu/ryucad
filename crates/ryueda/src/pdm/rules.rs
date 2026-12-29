//! The rules ryueda's content hashes were worked out by, version by
//! version (#2266). A release record holds a content hash and the version
//! that wrote it (`built_with`), and the hash's rule has changed with
//! ryueda, so an official record is judged by the rule it was written
//! under ([`judged`]); everything new is hashed by the last ([`today`]).
//!
//! **To change anything hashed, add a rule; never edit one.** That is a
//! built-in preset's values, a field of a preset or a footprint written
//! where it wasn't, or another file covered. Add a [`Rule`] whose `since`
//! is the version the change ships in, with its own copy of the built-in
//! presets under `rules/`, and leave every other as it is: released
//! boards rest on them. `the_last_rule_holds_the_built_in_presets` fails
//! until you do, and `tests/old_releases.rs` judges releases every
//! published version made.
//!
//! Exactly one rule judges a record. Trying the others when it fails
//! would let a changed record pass by whichever covers least.

use super::content;
use crate::board::preset::{self, Preset, Presets};
use crate::error::Result;
use crate::id::Id;
use crate::source::Source;
use ryupdm::product::{Judged, PartKind};
use ryupdm::record::{BuiltWith, Release};

/// How some versions of ryueda worked out content hashes.
#[derive(Debug)]
pub struct Rule {
    /// The first version, as `(major, minor, patch)`. Its pre-releases
    /// are of the same rule, though semver sorts them before it: each
    /// published pre-release's source hashes as its release's does.
    pub since: (u64, u64, u64),
    /// Boards are parts, and a design's hash covers its own.
    pub boards: bool,
    /// Testbenches, SPICE and Touchstone files are covered.
    pub sims: bool,
    /// A project preset's `via_in_pad` is `true`, not `"filled_capped"`.
    pub via_in_pad_is_a_bool: bool,
    /// Each built-in preset's canonical JSON as those versions hashed it.
    pub presets: &'static [(&'static str, &'static str)],
    /// The newest format those versions read of each kind of file they
    /// hashed; `None` for the last rule, whose version is this one.
    pub formats: Option<&'static [(&'static str, u64)]>,
}

/// Every rule, oldest first.
pub static RULES: [Rule; 3] = [
    // 0.1.0 and 0.2.0: no boards.
    Rule {
        since: (0, 1, 0),
        boards: false,
        sims: false,
        via_in_pad_is_a_bool: false,
        presets: &[],
        formats: Some(&[
            ("ryueda.design", 1),
            ("ryueda.block", 2),
            ("ryueda.component", 2),
            ("ryueda.net", 2),
            ("ryueda.instance", 2),
            ("ryueda.rail", 2),
            ("ryueda.class", 1),
            ("ryueda.layout", 5),
            ("ryueda.erc", 1),
            ("ryueda.libcomp", 2),
            ("ryueda.symbol", 2),
            ("ryueda.footprint", 1),
        ]),
    },
    // 0.3.0 to 0.3.2: boards (plan 14.D).
    Rule {
        since: (0, 3, 0),
        boards: true,
        sims: false,
        via_in_pad_is_a_bool: true,
        presets: &[
            ("jlc-2l", include_str!("rules/0.3.0/jlc-2l.json")),
            ("jlc-4l", include_str!("rules/0.3.0/jlc-4l.json")),
        ],
        formats: Some(&[
            ("ryueda.design", 1),
            ("ryueda.block", 2),
            ("ryueda.component", 2),
            ("ryueda.net", 2),
            ("ryueda.instance", 2),
            ("ryueda.rail", 2),
            ("ryueda.class", 1),
            ("ryueda.layout", 5),
            ("ryueda.erc", 1),
            ("ryueda.libcomp", 2),
            ("ryueda.symbol", 2),
            ("ryueda.footprint", 3),
            ("ryueda.board", 3),
            ("ryueda.placement", 2),
            ("ryueda.track", 2),
            ("ryueda.via", 3),
            ("ryueda.hole", 3),
            ("ryueda.keepout", 2),
            ("ryueda.pour", 1),
            ("ryueda.board-drawing", 1),
            ("ryueda.board-rules", 1),
        ]),
    },
    // 0.4.0 on: testbenches and models (12.C, 12.D), new preset values.
    Rule {
        since: (0, 4, 0),
        boards: true,
        sims: true,
        via_in_pad_is_a_bool: false,
        presets: &[
            ("jlc-2l", include_str!("rules/0.4.0/jlc-2l.json")),
            ("jlc-4l", include_str!("rules/0.4.0/jlc-4l.json")),
        ],
        formats: None,
    },
];

/// The rule this version writes records by.
pub fn today() -> &'static Rule {
    RULES.last().expect("a rule")
}

/// The numbers of a version `1.2.3` or `1.2.3-pre.4`.
fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let release = version.split_once('-').map_or(version, |(r, _)| r);
    let mut it = release.split('.').map(|n| {
        let plain = !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit());
        plain.then(|| n.parse::<u64>().ok()).flatten()
    });
    let v = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(v)
}

/// The rule of the build a record names. A build that can't say
/// (another product, no version, an unreleased build's `0.0.0`) and one
/// newer than this are judged by [`today`]'s.
pub fn of(built: &BuiltWith) -> &'static Rule {
    if built.product.as_deref() != Some(super::NAME) {
        return today();
    }
    numbers(&built.ryucad)
        .and_then(|v| RULES.iter().rev().find(|r| r.since <= v))
        .unwrap_or_else(today)
}

impl Rule {
    fn is_today(&self) -> bool {
        std::ptr::eq(self, today())
    }

    /// Whether the rule's versions read `kind` at `format`.
    pub(crate) fn reads_format(&self, kind: &str, format: u64) -> bool {
        self.formats
            .is_none_or(|l| l.iter().any(|(k, f)| *k == kind && format <= *f))
    }

    /// Whether the rule's versions read the file `bytes`: a JSON document
    /// by its kind and format; any other file they only hashed.
    pub(crate) fn reads(&self, bytes: &[u8]) -> bool {
        if self.formats.is_none() {
            return true;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes) else {
            return true;
        };
        match v["kind"].as_str() {
            Some(k) => self.reads_format(k, v["format"].as_u64().unwrap_or(1)),
            None => true,
        }
    }

    /// The JSON hashed of the preset a board names: a built-in as the
    /// rule holds it, else the project's own, else the default built-in's.
    pub(crate) fn preset(&self, own: &Presets, name: &str) -> String {
        let built_in = |name: &str| {
            self.presets
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, t)| (*t).to_owned())
        };
        built_in(name)
            .or_else(|| {
                let id = Id::parse(name, "preset").ok()?;
                Some(self.own_preset(own.get(&id)?.item.as_ref().ok()?))
            })
            .or_else(|| built_in("jlc-2l"))
            .expect("a rule that hashes boards holds the default preset")
    }

    fn own_preset(&self, p: &Preset) -> String {
        let mut v = serde_json::to_value(p).expect("a preset");
        if self.via_in_pad_is_a_bool && p.via_in_pad == preset::ViaInPadOffer::FilledCapped {
            v["via_in_pad"] = true.into();
        }
        crate::canonical::to_string(&v)
    }

    /// Whether the rule's versions could have written `record` of a part
    /// of `kind`: a board only where boards are parts, and only results
    /// they worked out.
    fn could_write(&self, kind: PartKind, record: &Release) -> bool {
        if kind == PartKind::Board && !self.boards {
            return false;
        }
        record.results.keys().all(|k| {
            k == "netlist"
                || k == "erc"
                || self.boards && (k.starts_with("drc") || k.starts_with("islands"))
        })
    }
}

/// `part` as the official release `record` is judged: by the rule of the
/// version it names, or by today's when that version couldn't have
/// written it (a record of a board or a board's results before 0.3.0, a
/// file covered in a format it doesn't read).
pub fn judged(src: &dyn Source, part: &Id, record: &Release) -> Result<Judged> {
    let kind = super::kind_of(src, part)?;
    let by = |rule: &'static Rule| match kind {
        PartKind::Board => content::board_hash_by(src, part, rule),
        _ => content::hash_by(src, part, rule),
    };
    let today = || by(today()).map(|h| Judged::today(h.hash));
    let rule = of(&record.built_with);
    if rule.is_today() || !rule.could_write(kind, record) {
        return today();
    }
    let h = by(rule)?;
    if h.too_new {
        return today();
    }
    let left_out = kind == PartKind::Design
        && (!rule.boards && !content::boards_of(src, part)?.is_empty()
            || !rule.sims && !content::sims_of(src, part)?.is_empty());
    Ok(Judged {
        content: h.hash,
        left_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A built-in preset edited without a rule of its own breaks every
    /// board released on it (#2266).
    #[test]
    fn the_last_rule_holds_the_built_in_presets() {
        let last = today();
        assert_eq!(last.presets.len(), preset::ALL.len());
        for p in preset::ALL {
            let live = crate::canonical::to_string(&serde_json::to_value(p).unwrap());
            let held = last.presets.iter().find(|(n, _)| *n == p.name);
            assert_eq!(
                held.map(|(_, t)| *t),
                Some(live.as_str()),
                "the built-in preset {} changed: boards are released on it, so don't edit pdm/rules/{}.{}.{}/; add a rule for the version this ships in (see pdm/rules.rs)",
                p.name,
                last.since.0,
                last.since.1,
                last.since.2
            );
        }
        assert!(last.formats.is_none());
        assert!(RULES.windows(2).all(|w| w[0].since < w[1].since));
    }

    #[test]
    fn a_record_is_judged_by_the_rule_of_the_version_it_names() {
        let of = |product: &str, v: &str| of(&BuiltWith::of_product(product, v, "c")).since;
        // Every published version, each pre-release as its source hashed.
        for (rule, versions) in [
            (
                (0, 1, 0),
                &[
                    "0.1.0-pre.1",
                    "0.1.0-pre.2",
                    "0.1.0-pre.3",
                    "0.1.0",
                    "0.2.0-pre.1",
                    "0.2.0-pre.2",
                    "0.2.0-pre.3",
                    "0.2.0",
                ][..],
            ),
            (
                (0, 3, 0),
                &[
                    "0.3.0-pre.1",
                    "0.3.0-pre.2",
                    "0.3.0",
                    "0.3.1-pre.1",
                    "0.3.1",
                    "0.3.2-pre.1",
                    "0.3.2",
                ][..],
            ),
            (
                (0, 4, 0),
                &[
                    "0.4.0-pre.1",
                    "0.4.0-pre.2",
                    "0.4.0-pre.3",
                    "0.4.0",
                    "0.4.1-pre.1",
                    "0.4.1",
                ][..],
            ),
        ] {
            for v in versions {
                assert_eq!(of("ryueda", v), rule, "{v}");
            }
        }
        // Ones that can't say: today's, never a looser one.
        let last = today().since;
        for v in [
            "0.0.0", "", "0.2", "0.2.0.1", "v0.2.0", "0.2.x", "+0.2.0", "0.-2.0", "9.0.0", "latest",
        ] {
            assert_eq!(of("ryueda", v), last, "{v:?}");
        }
        assert_eq!(of("ryuplm", "0.2.0"), last);
        let ryucad = BuiltWith {
            ryucad: "0.2.0".into(),
            ryukei: "0.2.0".into(),
            commit: "c".into(),
            product: None,
        };
        assert_eq!(super::of(&ryucad).since, last);
    }

    /// A record that can't be by the version it names is judged by
    /// today's rule, though its hash is that version's own.
    #[test]
    fn a_record_that_contradicts_its_version_is_judged_by_todays_rule() {
        let part = |s: &str| Id::parse(s, "part").unwrap();
        let (d, board) = (part("d"), part("main"));
        let src = content::tests::breakout_with_board_source();
        let first = &RULES[0];
        let record = |src: &dyn Source, results: &[&str]| Release {
            project: crate::id::ProjectId::parse(&"0".repeat(32)).unwrap(),
            part: d.clone(),
            label: "A".into(),
            content: content::hash_by(src, &d, first).unwrap().hash,
            properties: Default::default(),
            results: results
                .iter()
                .map(|k| ((*k).to_owned(), "h".to_owned()))
                .collect(),
            built_with: BuiltWith::of_product("ryueda", "0.2.0", "c"),
            released_by: ryupdm::record::ReleasedBy {
                name: None,
                email: None,
                participant: "agent".into(),
            },
            supersedes: None,
            note: None,
        };
        // Its own: judged as 0.2.0 hashed it, its board left out.
        let r = record(&src, &["erc", "netlist"]);
        let j = judged(&src, &d, &r).unwrap();
        assert_eq!((&j.content, j.left_out), (&r.content, true));
        let today = Judged::today(content::hash(&src, &d).unwrap());
        assert_ne!(today.content, r.content);
        // It names a board's results, or results no 0.2.0 worked out.
        for more in ["drc_main", "islands_main", "sim_i2c"] {
            let r = record(&src, &["erc", more]);
            assert_eq!(judged(&src, &d, &r).unwrap(), today, "{more}");
        }
        // It is of a board.
        assert_eq!(
            judged(&src, &board, &r).unwrap().content,
            content::board_hash(&src, &board).unwrap()
        );
        // A file it covers is in a format 0.2.0 doesn't read.
        let mut newer = src.clone();
        let at = "library/components/r_100k.json";
        let mut v: serde_json::Value = serde_json::from_slice(&newer[at]).unwrap();
        v["format"] = 3.into();
        newer.insert(at.into(), crate::canonical::to_string(&v).into_bytes());
        let r = record(&newer, &["erc", "netlist"]);
        assert_eq!(
            judged(&newer, &d, &r).unwrap(),
            Judged::today(content::hash(&newer, &d).unwrap())
        );
    }
}
