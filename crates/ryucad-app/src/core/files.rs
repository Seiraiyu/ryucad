//! The rows of the Files tab (ryucad 60.B, design 1893): every part and
//! assembly of the project once, the top ones first. Made from the part
//! list, so a part needn't be loaded to be listed, nor for what is wrong
//! with it to show.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::core::command;
use crate::core::model::Model;
use crate::core::pdm::States;
use crate::core::tree::{Badge, Row, Tint, conflicted, message, part_text, release_badges};

/// What the rows are made from.
pub struct Source<'a> {
    pub model: &'a Model,
    pub states: &'a States,
    /// Doctor's answer: its issues, by the files they name.
    pub doctor: Option<&'a Value>,
    /// `merge.status`'s answer, while a merge is under way.
    pub merge: Option<&'a Value>,
    /// Each part's PDM number and name, for search.
    pub pdm: &'a BTreeMap<String, String>,
    /// What is open, when it is one part or assembly.
    pub open: Option<&'a str>,
}

/// The headings, in order: a row's id, and its words.
pub const HEADINGS: [(&str, &str); 4] = [
    ("files:tops", "Top level"),
    ("files:assemblies", "Assemblies"),
    ("files:parts", "Parts"),
    ("files:unused", "Not used anywhere"),
];

/// Every row, in order: each heading something is under, then what is.
pub fn rows(src: &Source<'_>) -> Vec<Row> {
    let m = src.model;
    let ids: BTreeSet<&str> = (m.listed.keys().chain(m.parts.keys()))
        .map(String::as_str)
        .collect();
    let assemblies = ids.iter().any(|id| m.is_assembly(id));
    let mut under: [Vec<&str>; 4] = Default::default();
    for id in ids {
        // While nothing says who uses it, nothing is called unused.
        let unused = m.uses.used(id) == Some(false);
        under[match (m.is_assembly(id), unused) {
            (true, true) => 0,
            (true, false) => 1,
            (false, true) if assemblies => 3,
            (false, _) => 2,
        }]
        .push(id);
    }
    let conflicts: BTreeSet<String> = (conflicted(src.merge).into_iter())
        .map(|(part, _)| part)
        .collect();
    let damage = damage(src.doctor);
    let mut rows = Vec::new();
    for ((id, words), parts) in HEADINGS.iter().zip(under) {
        if parts.is_empty() {
            continue;
        }
        let mut head = Row::new((*id).to_owned(), 0, "files", (*words).to_owned());
        head.children = true;
        head.open = true;
        let at = rows.len();
        rows.push(head);
        for part in parts {
            let mut r = row(src, part);
            r.parent = Some(at);
            if conflicts.contains(part) {
                r.failed = true;
                let b = Badge::new("git-merge", Tint::Danger, "merge conflict");
                r.badges.push(b);
            }
            if let Some(why) = damage.get(part) {
                let b = Badge::new("stethoscope", Tint::Warn, why.join("\n"));
                r.badges.push(b);
            }
            rows.push(r);
        }
    }
    rows
}

/// How many parts have something wrong: what the tab's red mark says.
pub fn failing(rows: &[Row]) -> usize {
    rows.iter().filter(|r| r.failed).count()
}

fn row(src: &Source<'_>, id: &str) -> Row {
    let m = src.model;
    let state = src.states.get(id);
    let badge = state.map(crate::core::pdm::badge);
    let mut text = part_text(id, badge.as_deref(), &[]);
    let icon = if m.is_assembly(id) {
        "assembly"
    } else {
        "part"
    };
    let mut row = Row::new(format!("file:{id}"), 1, icon, String::new());
    row.tint = Tint::Accent;
    row.reference = Some(id.to_owned());
    row.menu = Some(command::Row::Part);
    row.words.extend(src.pdm.get(id).cloned());
    if let Some(s) = state {
        let (badges, weak) = release_badges(s, badge.as_deref().unwrap_or_default());
        row.badges.extend(badges);
        row.weak = weak;
        if let Some(w) = crate::core::pdm::reason(s) {
            row.tip = Some(format!("release state unknown: {w}"));
        }
    }
    // A loaded part's own report is the newer; the list says it of the
    // rest.
    let (broken, failed) = match (m.parts.get(id), m.listed.get(id)) {
        (Some(p), _) => {
            let failed = p.features.iter().filter(|f| f.error.is_some()).count();
            (p.error.as_ref(), failed as u64)
        }
        (None, Some(l)) => (l.error.as_ref(), l.failed.unwrap_or(0)),
        (None, None) => (None, 0),
    };
    if let Some(e) = broken {
        let why = message(e);
        text.push_str(" (broken)");
        row.fail(&why);
        row.tip = Some(why);
    } else if failed > 0 {
        text.push_str(&format!(" ({failed} failed)"));
        let s = if failed == 1 { "" } else { "s" };
        row.fail(&format!("{failed} feature{s} failed"));
    }
    row.side = if src.open == Some(id) {
        Some("open now".to_owned())
    } else {
        m.uses.total(id).map(|n| format!("\u{d7} {n}"))
    };
    row.text = text;
    row
}

/// What doctor found in each part's files.
fn damage(doctor: Option<&Value>) -> BTreeMap<&str, Vec<&str>> {
    let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let issues = doctor.and_then(|d| d["issues"].as_array());
    for i in issues.into_iter().flatten() {
        let parts: BTreeSet<&str> = (i["files"].as_array().into_iter().flatten())
            .filter_map(|f| f.as_str()?.strip_prefix("parts/")?.split_once('/'))
            .map(|(part, _)| part)
            .collect();
        for p in parts {
            let why = i["message"].as_str().unwrap_or_default();
            by.entry(p).or_default().push(why);
        }
    }
    by
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::Listed;
    use crate::core::route::Uses;
    use crate::core::tree::Tree;
    use serde_json::json;

    /// `name:` is an assembly, `name` a part; then what it uses.
    type Parts<'a> = &'a [(&'a str, &'a [(&'a str, u64)])];

    /// A project nothing of which is loaded.
    fn project(parts: Parts) -> Model {
        let mut m = Model::default();
        for (id, _) in parts {
            let kind = if id.ends_with(':') {
                "assembly"
            } else {
                "part"
            };
            let l = Listed::from_json(&json!({"kind": kind, "features": 1, "revision": "r"}));
            m.listed.insert(id.trim_end_matches(':').to_owned(), l);
        }
        m.uses = Uses::new(parts.iter().map(|(id, used)| {
            let used = Some(used.iter().copied());
            (id.trim_end_matches(':'), id.ends_with(':'), used)
        }));
        m
    }

    fn lamp() -> Model {
        project(&[
            ("lamp:", &[("arm", 1), ("screw", 2)]),
            ("arm:", &[("screw", 7), ("tube", 1)]),
            ("screw", &[]),
            ("tube", &[("bracket", 1)]),
            ("bracket", &[]),
            ("old-shade", &[]),
        ])
    }

    fn made(m: &Model, f: impl FnOnce(&mut Source<'_>)) -> Vec<Row> {
        let (states, pdm) = (States::default(), BTreeMap::new());
        let mut src = Source {
            model: m,
            states: &states,
            doctor: None,
            merge: None,
            pdm: &pdm,
            open: None,
        };
        f(&mut src);
        rows(&src)
    }

    /// Each row as `heading` or `  words | side`.
    fn said(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| {
                let side = r.side.as_ref().map_or(String::new(), |s| format!(" | {s}"));
                format!("{}{}{side}", "  ".repeat(r.depth), r.text)
            })
            .collect()
    }

    fn at<'a>(rows: &'a [Row], part: &str) -> &'a Row {
        let id = format!("file:{part}");
        rows.iter().find(|r| r.id == id).expect("its row")
    }

    #[test]
    fn headings_follow_what_uses_what() {
        let rows = made(&lamp(), |s| s.open = Some("lamp"));
        assert_eq!(
            said(&rows),
            [
                "Top level",
                "  lamp | open now",
                "Assemblies",
                "  arm | × 1",
                "Parts",
                "  bracket | × 1",
                "  screw | × 9",
                "  tube | × 1",
                "Not used anywhere",
                "  old-shade",
            ]
        );
        // Each under its heading, which starts open.
        for r in rows.iter().filter(|r| r.depth == 1) {
            assert!(rows[r.parent.expect("a heading")].open, "{}", r.id);
        }
    }

    /// Loaded or only listed, or both.
    #[test]
    fn each_part_is_listed_once() {
        let mut m = lamp();
        m.apply_part(&json!({"part": "screw", "revision": "r", "features": []}));
        m.apply_part(&json!({"part": "fresh", "revision": "r", "features": []}));
        let rows = made(&m, |_| {});
        let count = |p: &str| rows.iter().filter(|r| r.id == format!("file:{p}")).count();
        assert_eq!((count("screw"), count("fresh"), count("arm")), (1, 1, 1));
        let fresh = at(&rows, "fresh").parent.unwrap();
        assert_eq!(rows[fresh].text, "Parts", "nothing says yet who uses it");
    }

    #[test]
    fn no_assemblies_is_one_heading() {
        let loose = project(&[("jig", &[]), ("pin", &[])]);
        assert_eq!(said(&made(&loose, |_| {})), ["Parts", "  jig", "  pin"]);
        assert!(made(&Model::default(), |_| {}).is_empty());
    }

    #[test]
    fn without_uses_nothing_is_called_unused() {
        let mut m = lamp();
        m.uses = Uses::default();
        let rows = made(&m, |_| {});
        let heads = rows.iter().filter(|r| r.depth == 0);
        let heads: Vec<&str> = heads.map(|r| r.text.as_str()).collect();
        assert_eq!(heads, ["Assemblies", "Parts"]);
        assert!(rows.iter().all(|r| r.side.is_none()));
    }

    #[test]
    fn a_part_not_loaded_shows_its_failure() {
        let mut m = lamp();
        m.listed.get_mut("screw").unwrap().failed = Some(2);
        let why = json!({"code": "invalid_feature", "message": "x.json doesn't read"});
        m.listed.get_mut("tube").unwrap().error = Some(why);
        let rows = made(&m, |_| {});
        let (screw, tube) = (at(&rows, "screw"), at(&rows, "tube"));
        assert_eq!(screw.text, "screw (2 failed)");
        assert_eq!(screw.badges[0].tip, "2 features failed");
        assert_eq!(tube.text, "tube (broken)");
        assert!(tube.tip.as_ref().unwrap().contains("x.json doesn't read"));
        assert!(screw.failed && tube.failed && !at(&rows, "arm").failed);
        assert_eq!(failing(&rows), 2);
        // Once loaded, its own report says: it built since.
        m.apply_part(&json!({"part": "screw", "revision": "s", "features": [
            {"id": "b", "type": "box", "ok": true, "hash": "1", "solids": ["b"]}]}));
        assert!(!at(&made(&m, |_| {}), "screw").failed);
    }

    #[test]
    fn conflicts_and_doctors_findings_mark_their_part() {
        let merge = json!({"conflicts": [
            {"concerns": {"part": "arm", "feature": "m1"}}, {"concerns": {"part": "arm"}}]});
        let doctor = json!({"issues": [
            {"message": "a stray file", "files": ["parts/tube/x", "parts/tube/y"]},
            {"message": "no name", "files": ["ryucad.json"]}]});
        let m = lamp();
        let rows = made(&m, |s| (s.merge, s.doctor) = (Some(&merge), Some(&doctor)));
        let badges = |p: &str| -> Vec<(&str, String)> {
            let b = at(&rows, p).badges.iter();
            b.map(|b| (b.icon, b.tip.clone())).collect()
        };
        assert_eq!(badges("arm"), [("git-merge", "merge conflict".into())]);
        assert_eq!(badges("tube"), [("stethoscope", "a stray file".into())]);
        assert_eq!(failing(&rows), 1, "doctor's finding is a warning");
        assert!(badges("screw").is_empty());
    }

    #[test]
    fn search_reads_names_and_pdm_numbers() {
        let m = lamp();
        let pdm = BTreeMap::from([("tube".to_owned(), "P-1042 Steel tube".to_owned())]);
        let (states, mut t) = (States::default(), Tree::default());
        let rows = rows(&Source {
            model: &m,
            states: &states,
            doctor: None,
            merge: None,
            pdm: &pdm,
            open: None,
        });
        let mut found = |q: &str| -> Vec<String> {
            t.query = q.into();
            let shown = t.shown(&rows, &|_, _| false);
            shown.iter().map(|s| rows[s.index].text.clone()).collect()
        };
        assert_eq!(found("p-1042"), ["Parts", "tube"]);
        assert_eq!(found("shade"), ["Not used anywhere", "old-shade"]);
    }

    #[test]
    fn every_icon_is_on_the_icon_sheet() {
        let m = lamp();
        let sheet = crate::core::tree::SHEET.iter().flat_map(|(_, e)| *e);
        let sheet: Vec<&str> = sheet.map(|e| e.1).collect();
        for icon in ["git-merge", "stethoscope", "x-circle"] {
            assert!(sheet.contains(&icon), "{icon}");
        }
        for r in made(&m, |_| {}) {
            assert!(sheet.contains(&r.icon), "{}", r.icon);
        }
    }
}
