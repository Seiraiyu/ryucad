//! What each part places, for walking up from a part to what uses it: a
//! window draws the path to what is open from this alone (#2403).
//!
//! The counts are the working files' own, one level deep, as
//! `bom.where_used` counts them with `direct` and `working`: an instance is
//! one, a pattern's copies are each one, an insert is one. Another
//! project's part isn't counted: its ID means nothing here. A feature that
//! can't be read is left out and spoils nothing else, since `check` and the
//! rebuild already say what is wrong with it.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::doc::assembly::Rev;
use crate::doc::files::{Feature, PartKind};
use crate::doc::id::{CopyKey, Id};
use crate::doc::mate::InstancePattern;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::part::part_kind;
use crate::session::Session;
use ryupdm::structure;

/// How many of each part of this project a part places.
pub(crate) type Uses = BTreeMap<Id, u64>;

/// What every part places, by part.
pub(crate) type ByPart = BTreeMap<Id, Arc<Uses>>;

/// The counts as last made, each checked against the revision it was made
/// from. A pattern that follows another part's places moves with that part,
/// so an assembly holding one is counted again whenever any file changes.
#[derive(Default)]
pub(crate) struct Kept {
    by: BTreeMap<Id, One>,
    /// The epoch all of them were last checked at.
    at: Option<u64>,
}

struct One {
    revision: String,
    follows: bool,
    uses: Arc<Uses>,
}

/// What every part places, by part. A part missing from it places nothing;
/// an assembly is always there.
pub(crate) fn all(session: &mut Session) -> ByPart {
    let mut kept = session.caches_mut().take_uses();
    refresh(session, &mut kept);
    let out = kept
        .by
        .iter()
        .map(|(id, one)| (id.clone(), one.uses.clone()))
        .collect();
    session.caches_mut().put_uses(kept);
    out
}

fn refresh(session: &mut Session, kept: &mut Kept) {
    let epoch = session.epoch();
    if kept.at == Some(epoch) {
        return;
    }
    let mut following = Vec::new();
    let mut by = BTreeMap::new();
    for (id, part) in &session.project().parts {
        if let Some(one) = kept.by.remove(id)
            && one.revision == part.revision
            && !one.follows
        {
            by.insert(id.clone(), one);
            continue;
        }
        let assembly = part_kind(part) == PartKind::Assembly;
        let follows = assembly && follows(part);
        let uses = count(part, &mut |_, _| Err(unread()));
        if follows {
            following.push(id.clone());
        }
        if assembly || !uses.is_empty() {
            let one = One {
                revision: part.revision.clone(),
                follows,
                uses: Arc::new(uses),
            };
            by.insert(id.clone(), one);
        }
    }
    kept.by = by;
    if !following.is_empty() {
        // Without the release branch no pattern can be followed: what the
        // files say alone stands.
        let read = crate::bom::reading(session, None, |reader, _| {
            let project = reader.project;
            Ok(following
                .into_iter()
                .map(|id| {
                    let part = &project.parts[&id];
                    let uses = count(part, &mut |_, p| structure::driven_keys(reader, part, p));
                    (id, uses)
                })
                .collect::<Vec<_>>())
        });
        for (id, uses) in read.map(|(_, u)| u).unwrap_or_default() {
            if let Some(one) = kept.by.get_mut(&id) {
                one.uses = Arc::new(uses);
            }
        }
    }
    kept.at = Some(epoch);
}

/// Whether a pattern of the assembly takes its places from another part.
fn follows(part: &Part) -> bool {
    part.features
        .values()
        .any(|f| matches!(f, Ok(Feature::InstancePattern(p)) if p.form.driven()))
}

fn unread() -> Error {
    Error::new(Code::DependencyFailed, "counted with the parts it follows")
}

fn count(part: &Part, keys: &mut dyn FnMut(&Id, &InstancePattern) -> Result<Vec<CopyKey>>) -> Uses {
    let mut uses = Uses::new();
    let mut add = |of: &Id, rev: &Rev| {
        if !matches!(rev, Rev::Foreign { .. }) {
            *uses.entry(of.clone()).or_default() += 1;
        }
    };
    for o in structure::occurrences_with(part, keys).0 {
        add(&o.part, &o.rev);
    }
    for fid in part.order() {
        if let Some(Ok(Feature::Insert(i))) = part.features.get(fid) {
            add(&i.part, &i.rev);
        }
    }
    uses
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::tests::{id, insert_in, place_in, released};
    use crate::places::tests::{must, tray};
    use serde_json::{Value, json};

    /// What `part.uses` says each part uses.
    fn listed(s: &mut Session) -> BTreeMap<String, Value> {
        serde_json::from_value(must(s, "part.uses", json!({}))["uses"].take()).unwrap()
    }

    /// Every assembly's count of `part`, and each part inserting it, as
    /// `bom.where_used` has them.
    fn where_used(s: &mut Session, part: &str) -> BTreeMap<String, u64> {
        let v = must(
            s,
            "bom.where_used",
            json!({"part": part, "direct": true, "no_dependents": true}),
        );
        assert_eq!(v["problems"], json!([]));
        let mut out = BTreeMap::new();
        for w in v["working"].as_array().unwrap() {
            let by = w["assembly"].as_str().or(w["part"].as_str()).unwrap();
            *out.entry(by.to_owned()).or_default() += w["count"].as_u64().unwrap_or(1);
        }
        out
    }

    fn agrees(s: &mut Session) {
        let l = listed(s);
        let parts: Vec<Id> = s.project().parts.keys().cloned().collect();
        for p in parts {
            let ours: BTreeMap<String, u64> = l
                .iter()
                .filter_map(|(by, u)| Some((by.clone(), u[p.as_str()].as_u64()?)))
                .collect();
            assert_eq!(ours, where_used(s, p.as_str()), "{p}");
        }
    }

    #[test]
    fn uses_counts_as_where_used_does() {
        let (dir, mut s) = tray();
        // The pack follows the tray's grid (4 copies and the seed), and a crate holds two
        // packs, a row of screws with one skipped, and the tray again.
        must(
            &mut s,
            "feature.add",
            json!({"part": "pack", "type": "instance_pattern", "id": "screws",
                   "instances": ["screw-0"], "form": "feature", "on": "pack/lid/grid"}),
        );
        must(
            &mut s,
            "part.create",
            json!({"part": "crate", "kind": "assembly"}),
        );
        must(
            &mut s,
            "part.create",
            json!({"part": "empty", "kind": "assembly"}),
        );
        must(&mut s, "part.create", json!({"part": "case"}));
        for (i, of) in [("a", "pack"), ("b", "pack"), ("c", "tray"), ("d", "screw")] {
            must(
                &mut s,
                "feature.add",
                json!({"part": "crate", "type": "instance", "id": i, "of": of}),
            );
        }
        must(
            &mut s,
            "feature.add",
            json!({"part": "crate", "type": "instance_pattern", "id": "line",
                   "instances": ["d"], "direction": "x", "spacing": 20, "count": 4,
                   "skip": [2]}),
        );
        insert_in(dir.path(), "case", "in", "tray", json!("working"));
        s.reload().unwrap();
        let l = listed(&mut s);
        assert_eq!(l["pack"], json!({"tray": 1, "screw": 7}));
        assert_eq!(l["crate"], json!({"pack": 2, "tray": 1, "screw": 3}));
        assert_eq!(l["case"], json!({"tray": 1}));
        assert_eq!(l["empty"], json!({}), "an assembly always says");
        assert_eq!(l.len(), 4, "a part that uses nothing doesn't: {l:?}");
        agrees(&mut s);
    }

    #[test]
    fn a_released_revision_counts_and_another_projects_part_does_not() {
        let (dir, mut s) = released();
        let r = dir.path();
        place_in(r, "frame", "b1", "bolt", json!({"label": "A"}), [0.0; 3]);
        place_in(r, "frame", "b2", "bolt", json!("working"), [0.1, 0.0, 0.0]);
        s.reload().unwrap();
        agrees(&mut s);
        // The same ID in another project is another part.
        place_in(
            r,
            "frame",
            "b3",
            "bolt",
            json!({"label": "A"}),
            [0.2, 0.0, 0.0],
        );
        let f = crate::doc::project::feature_path(r, &id("frame"), &id("b3"));
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        v["project"] = json!("0123456789abcdef0123456789abcdef");
        v["format"] = json!(6);
        crate::doc::project::write_json(&f, &v).unwrap();
        s.reload().unwrap();
        let part = s.project().part(&id("frame")).unwrap();
        assert!(part.features[&id("b3")].is_ok(), "{:?}", part.features);
        assert_eq!(listed(&mut s)["frame"], json!({"bolt": 2}));
    }

    #[test]
    fn uses_follows_an_edit() {
        let (_dir, mut s) = tray();
        must(
            &mut s,
            "feature.add",
            json!({"part": "pack", "type": "instance_pattern", "id": "bolts",
                   "instances": ["bolt-0"], "form": "feature", "on": "pack/lid/row"}),
        );
        assert_eq!(listed(&mut s)["pack"]["screw"], 5);
        // Another part's edit, which leaves the pack's own files alone.
        let was = s.project().part(&id("pack")).unwrap().revision.clone();
        must(
            &mut s,
            "sketch.edit",
            json!({"part": "tray", "sketch": "layout",
                   "ops": [{"op": "add", "id": "p7", "type": "point", "at": [35, 35]}]}),
        );
        assert_eq!(s.project().part(&id("pack")).unwrap().revision, was);
        assert_eq!(listed(&mut s)["pack"]["screw"], 6);
        must(
            &mut s,
            "feature.delete",
            json!({"part": "pack", "id": "pin-0"}),
        );
        assert_eq!(listed(&mut s)["pack"], json!({"tray": 1, "screw": 5}));
        agrees(&mut s);
        // Nothing moved: nothing is counted.
        let kept = s.caches_mut().take_uses();
        assert_eq!(kept.at, Some(s.epoch()));
        s.caches_mut().put_uses(kept);
    }

    #[test]
    fn a_broken_feature_leaves_the_list_whole() {
        let (dir, mut s) = tray();
        must(
            &mut s,
            "feature.add",
            json!({"part": "pack", "type": "instance_pattern", "id": "screws",
                   "instances": ["screw-0"], "form": "feature", "on": "pack/lid/grid"}),
        );
        let f = crate::doc::project::feature_path(dir.path(), &id("pack"), &id("bolt-0"));
        std::fs::write(&f, "{").unwrap();
        s.reload().unwrap();
        assert_eq!(listed(&mut s)["pack"], json!({"tray": 1, "screw": 6}));
        // What the pattern follows gone: its copies are left out alone.
        let f = crate::doc::project::feature_path(dir.path(), &id("tray"), &id("grid"));
        std::fs::write(&f, "{").unwrap();
        s.reload().unwrap();
        assert_eq!(listed(&mut s)["pack"], json!({"tray": 1, "screw": 2}));
    }

    #[test]
    fn a_change_of_what_is_placed_is_told_and_no_other() {
        use crate::notify::Topic;
        use crate::testing::{call_live, drain};
        let (_dir, mut s) = tray();
        let mut live = crate::live::Live::new();
        let sub = live.hub.subscribe("w", &[Topic::Model]);
        let mut told = |method: &str, params: Value| {
            call_live(&mut s, &mut live, None, method, params).unwrap();
            crate::server::flush(&mut live, &mut s);
            live.hub.send(Topic::Model, "marker", &json!({}));
            let got = drain(&sub);
            assert!(got.iter().any(|(m, _)| m == "model.changed"), "{got:?}");
            got.iter().any(|(_, p)| p["uses_changed"] == true)
        };
        let longer = |mm: u32| json!({"part": "screw", "id": "shank", "params": {"height": mm}});
        // The first time says it, whatever moved: nobody knows yet.
        told("feature.edit", longer(9));
        assert!(!told("feature.edit", longer(10)), "a part's own shape");
        let pin = json!({"part": "pack", "type": "instance", "id": "pin-1", "of": "screw"});
        assert!(told("feature.add", pin));
        assert!(!told("feature.edit", longer(11)));
        assert!(told(
            "feature.delete",
            json!({"part": "pack", "id": "pin-1"})
        ));
    }
}
