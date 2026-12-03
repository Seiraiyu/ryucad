//! A board between two revisions (design 1035, plan 14.B): its objects by
//! file, counted by kind or listed by key, its DRC, and the marks a
//! compare draws, decided here once so `diff`, `board.scene --compare`
//! and `board render --compare` never disagree. Files are compared as
//! written ([`crate::diff::file`]), so a member this module doesn't name
//! still shows, by JSON pointer.

use super::file::{BOARDS, DRAWINGS, HOLES, KEEPOUTS, PLACEMENTS, POURS, TRACKS, VIAS};
use crate::diff::{changes, file, ids_in, json_at};
use ryu_session::fresh::Files;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// A board's object folders: the name `diff` gives their kind, the
/// folder, and an object's reference word (`<board>:<word>/<id>`; a
/// placement's reference is its part's).
pub const KINDS: [(&str, &str, &str); 7] = [
    ("placements", PLACEMENTS, "placement"),
    ("tracks", TRACKS, "track"),
    ("vias", VIAS, "via"),
    ("holes", HOLES, "hole"),
    ("pours", POURS, "pour"),
    ("keepouts", KEEPOUTS, "keepout"),
    ("drawings", DRAWINGS, "drawing"),
];

/// The boards on either side, by ID: every folder under `boards/`.
pub fn board_ids(from: &Files, to: &Files) -> BTreeSet<String> {
    let prefix = format!("{BOARDS}/");
    from.keys()
        .chain(to.keys())
        .filter_map(|p| {
            p.strip_prefix(&prefix)?
                .split_once('/')
                .map(|(b, _)| b.to_owned())
        })
        .collect()
}

/// One object of a board, as its file reads on each side.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    /// As [`KINDS`] names it: `placements`, `tracks`, …
    pub kind: &'static str,
    /// The file's stem: a placement's (`s1.u1`) or an ID.
    pub key: String,
    pub path: String,
    /// `added`, `removed`, `changed`, `invalid`, or `same` (with `all`).
    pub status: &'static str,
    pub from: Option<Value>,
    pub to: Option<Value>,
}

/// `added`, `removed`, `changed`, `invalid` or `same`, as
/// [`crate::diff::file`] says it.
fn status_of(e: &Value) -> &'static str {
    match e["status"].as_str() {
        Some("added") => "added",
        Some("removed") => "removed",
        Some("changed") => "changed",
        Some("invalid") => "invalid",
        _ => "same",
    }
}

/// Every object of board `board` whose file differs between the sides
/// (with `all`, the same too), by kind in [`KINDS`]' order, then by key.
pub fn objects(from: &Files, to: &Files, board: &str, all: bool) -> Vec<Object> {
    let dir = format!("{BOARDS}/{board}");
    let mut out = Vec::new();
    for (kind, folder, _) in KINDS {
        for key in ids_in(from, to, &format!("{dir}/{folder}")) {
            let path = format!("{dir}/{folder}/{key}.json");
            let st = status_of(&file(from, to, &path));
            if st == "same" && !all {
                continue;
            }
            out.push(Object {
                kind,
                from: json_at(from, &path),
                to: json_at(to, &path),
                key,
                path,
                status: st,
            });
        }
    }
    out
}

/// Objects counted by kind: `{<kind>: {added, removed, changed}}`, every
/// kind present (an invalid file counts as changed).
pub fn counts(objects: &[Object]) -> Value {
    let mut out = Map::new();
    for (kind, _, _) in KINDS {
        let n = |s: &str| {
            objects
                .iter()
                .filter(|o| {
                    o.kind == kind && (o.status == s || (s == "changed" && o.status == "invalid"))
                })
                .count()
        };
        out.insert(
            kind.into(),
            json!({"added": n("added"), "removed": n("removed"), "changed": n("changed")}),
        );
    }
    Value::Object(out)
}

/// The members a placement's place is: what `moved`, `rotated` and
/// `flipped` say.
const PLACED: [&str; 3] = ["at", "rotation_mdeg", "side"];

/// A placement's `at`, `rotation_mdeg` (0 when absent) and `side` (`top`
/// when absent), as written.
fn place(v: Option<&Value>) -> (Value, Value, Value) {
    let get = |k: &str| v.and_then(|v| v.get(k)).cloned();
    (
        get("at").unwrap_or(Value::Null),
        get("rotation_mdeg").unwrap_or(json!(0)),
        get("side").unwrap_or(json!("top")),
    )
}

/// `v` less [`PLACED`].
fn unplaced_members(v: Option<&Value>) -> Option<Value> {
    let mut o = v?.as_object()?.clone();
    for k in PLACED {
        o.remove(k);
    }
    Some(Value::Object(o))
}

/// A changed placement's entry members: `moved {from, to, by}`, `rotated
/// {from, to}`, `flipped {from, to}` when they differ, and every other
/// member that differs, by pointer, in `changes`.
pub fn placement(a: Option<&Value>, b: Option<&Value>) -> Map<String, Value> {
    let mut e = Map::new();
    let ((pa, ra, sa), (pb, rb, sb)) = (place(a), place(b));
    if pa != pb {
        let xy = |p: &Value| [p[0].as_i64().unwrap_or(0), p[1].as_i64().unwrap_or(0)];
        let (f, t) = (xy(&pa), xy(&pb));
        e.insert(
            "moved".into(),
            json!({"from": pa, "to": pb, "by": [t[0] - f[0], t[1] - f[1]]}),
        );
    }
    if ra != rb {
        e.insert("rotated".into(), json!({"from": ra, "to": rb}));
    }
    if sa != sb {
        e.insert("flipped".into(), json!({"from": sa, "to": sb}));
    }
    let mut c = Vec::new();
    changes(
        "",
        unplaced_members(a).as_ref(),
        unplaced_members(b).as_ref(),
        &mut c,
    );
    if !c.is_empty() {
        e.insert("changes".into(), json!(c));
    }
    e
}

/// Whether two sides of a placement differ only in [`PLACED`].
pub fn only_placed(a: Option<&Value>, b: Option<&Value>) -> bool {
    a.is_some() && b.is_some() && unplaced_members(a) == unplaced_members(b) && place(a) != place(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_session::fresh::Files;

    /// Files from `(path, json)` pairs, as a revision holds them.
    pub(crate) fn files(list: &[(&str, serde_json::Value)]) -> Files {
        list.iter()
            .map(|(p, v)| {
                (
                    (*p).to_string(),
                    crate::canonical::to_string(v).into_bytes().into(),
                )
            })
            .collect()
    }

    #[test]
    fn objects_are_files_counted_by_kind() {
        let a = files(&[
            ("boards/b/board.json", json!({"kind": "ryueda.board", "name": "B"})),
            ("boards/b/tracks/t1.json", json!({"net": "a", "width_nm": 1})),
            ("boards/b/tracks/t2.json", json!({"net": "a", "width_nm": 1})),
            ("boards/b/vias/v1.json", json!({"net": "a"})),
        ]);
        let b = files(&[
            ("boards/b/board.json", json!({"kind": "ryueda.board", "name": "B"})),
            ("boards/b/tracks/t1.json", json!({"net": "a", "width_nm": 2})),
            ("boards/b/tracks/t3.json", json!({"net": "a", "width_nm": 1})),
            ("boards/b/vias/v1.json", json!({"net": "a"})),
        ]);
        let objs = objects(&a, &b, "b", false);
        let got: Vec<(&str, &str, &str)> = objs
            .iter()
            .map(|o| (o.kind, o.key.as_str(), o.status))
            .collect();
        assert_eq!(
            got,
            [
                ("tracks", "t1", "changed"),
                ("tracks", "t2", "removed"),
                ("tracks", "t3", "added")
            ]
        );
        let c = counts(&objs);
        assert_eq!(c["tracks"], json!({"added": 1, "removed": 1, "changed": 1}));
        assert_eq!(c["vias"], json!({"added": 0, "removed": 0, "changed": 0}));
        assert_eq!(board_ids(&a, &b), BTreeSet::from(["b".to_string()]));
        assert_eq!(objects(&a, &b, "b", true).len(), 4);
    }

    #[test]
    fn a_placement_says_moved_rotated_flipped_and_its_other_members() {
        let a = json!({"kind": "ryueda.placement", "format": 1, "at": [1000, 2000]});
        let b = json!({"kind": "ryueda.placement", "format": 2, "at": [3000, 2000],
                       "rotation_mdeg": 90000, "side": "bottom", "group": "pwr"});
        let e = Value::Object(placement(Some(&a), Some(&b)));
        assert_eq!(
            e["moved"],
            json!({"from": [1000, 2000], "to": [3000, 2000], "by": [2000, 0]})
        );
        assert_eq!(e["rotated"], json!({"from": 0, "to": 90000}));
        assert_eq!(e["flipped"], json!({"from": "top", "to": "bottom"}));
        let at: Vec<&str> = e["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["at"].as_str().unwrap())
            .collect();
        assert_eq!(at, ["/format", "/group"]);
        assert!(!only_placed(Some(&a), Some(&b)));
        // Only the place: a move alone.
        let c = json!({"kind": "ryueda.placement", "format": 1, "at": [1000, 5000]});
        assert!(only_placed(Some(&a), Some(&c)));
        assert!(Value::Object(placement(Some(&a), Some(&c))).get("rotated").is_none());
    }
}
