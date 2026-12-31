//! What a participant's window hides: session state, like selection and
//! camera, never in Git.
//!
//! A participant hides occurrences of assemblies and solids of parts. A
//! reference to hide or show may name a whole part or assembly
//! (`<part>`), an instance at any depth (`<asm>/<inst>[/<inst>…]`,
//! which reaches every occurrence under it, a pattern's copy
//! `<asm>/<pattern>:<i>/<seed>` included) or a part's solid by its
//! founder (`<part>/<solid>`). The hidden set is kept as what those reach
//! at the leaves: each occurrence (`<asm>/<path>`) or solid
//! (`<part>/<solid>`), so hiding a subassembly and showing one of its
//! bolts leaves the rest of it hidden. A part's datums, paths and helices
//! that built are leaves too (`<part>/<datum>`), as its solids are. Faces, edges and
//! vertices can't be hidden on their own.
//!
//! What a window draws see-through by hand is kept the same way, from the
//! same references ([`Doing::SeeThrough`]).

use crate::doc::assembly::Rev;
use crate::doc::files::PartKind;
use crate::doc::id::Id;
use crate::entity::EntityRef;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use std::collections::BTreeSet;

/// Everything of `part` that can be hidden: an assembly's occurrences, a
/// part's solids as the model shows them.
pub fn leaves(session: &mut Session, part: &Id) -> Result<Vec<String>> {
    let p = session.project().part(part)?;
    if crate::part::part_kind(p) == PartKind::Assembly {
        let model = session.model(part, &Rev::Working)?;
        return Ok(model
            .occurrences
            .iter()
            .map(|o| format!("{part}/{}", crate::assembly::path_text(&o.path)))
            .collect());
    }
    let solids = crate::solid::Solids::of(p);
    let built = session.rebuilt(part)?;
    let datums = built
        .features
        .iter()
        .filter(|(_, r)| {
            matches!(
                r,
                Ok(crate::rebuild::Output::Datum(_) | crate::rebuild::Output::Path(_))
            )
        })
        .map(|(id, _)| format!("{part}/{id}"));
    Ok(built
        .shown(&solids)
        .iter()
        .map(|s| format!("{part}/{}", s.solid))
        .chain(datums)
        .collect())
}

/// What a set of leaves is for, as refusals say it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Doing {
    #[default]
    Hide,
    SeeThrough,
}

impl Doing {
    /// The refusal of a face, edge or vertex.
    fn whole(self, reference: &str) -> Error {
        let instead = match self {
            Doing::Hide => "hide occurrences or solids",
            Doing::SeeThrough => "make occurrences or solids see-through",
        };
        Error::new(
            Code::InvalidParam,
            format!("{reference} is a face, edge or vertex; {instead}"),
        )
        .with("entity", reference)
    }

    /// The refusal of a reference that reaches nothing.
    fn nothing(self, reference: &str) -> Error {
        let can = match self {
            Doing::Hide => "be hidden",
            Doing::SeeThrough => "be made see-through",
        };
        Error::new(
            Code::NotFound,
            format!("{reference} reaches nothing that can {can}"),
        )
        .with("entity", reference)
    }
}

/// What `reference` reaches at the leaves; `not_found` if nothing, and
/// `invalid_param` for a face, edge or vertex.
pub fn reach(session: &mut Session, reference: &str) -> Result<Vec<String>> {
    reach_for(session, reference, Doing::Hide)
}

fn reach_for(session: &mut Session, reference: &str, doing: Doing) -> Result<Vec<String>> {
    let (part, rest) = match reference.split_once('/') {
        Some((p, r)) => (Id::parse(p, "part")?, Some(r)),
        None => (Id::parse(reference, "part")?, None),
    };
    let all = leaves(session, &part)?;
    let Some(rest) = rest else {
        return Ok(all);
    };
    let assembly = crate::part::part_kind(session.project().part(&part)?) == PartKind::Assembly;
    let prefix = if assembly {
        let r = EntityRef::parse(reference)?.in_assembly();
        if !r.is_occurrence() {
            return Err(doing.whole(reference));
        }
        format!("{part}/{}", crate::assembly::path_text(&r.path))
    } else {
        if rest.contains('/') {
            return Err(doing.whole(reference));
        }
        format!("{part}/{rest}")
    };
    let reached: Vec<String> = all
        .into_iter()
        .filter(|l| *l == prefix || l.starts_with(&format!("{prefix}/")))
        .collect();
    if reached.is_empty() {
        return Err(doing.nothing(reference));
    }
    Ok(reached)
}

/// What every reference reaches, together.
pub fn reach_all(session: &mut Session, references: &[String]) -> Result<BTreeSet<String>> {
    reach_all_for(session, references, Doing::Hide)
}

/// [`reach_all`] of what a render draws see-through.
pub fn through_all(session: &mut Session, references: &[String]) -> Result<BTreeSet<String>> {
    reach_all_for(session, references, Doing::SeeThrough)
}

fn reach_all_for(
    session: &mut Session,
    references: &[String],
    doing: Doing,
) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for r in references {
        out.extend(reach_for(session, r, doing)?);
    }
    Ok(out)
}

/// A change to a hidden set: everything shown first (`all`), then
/// `isolate` (everything else in their parts hidden), then `show`, then
/// `hide`.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub all: bool,
    pub isolate: Vec<String>,
    pub show: Vec<String>,
    pub hide: Vec<String>,
    /// What the set is for.
    pub doing: Doing,
}

/// `hidden` after `change`. Nothing changes unless every reference
/// reaches something.
pub fn apply(
    session: &mut Session,
    hidden: &BTreeSet<String>,
    change: &Change,
) -> Result<BTreeSet<String>> {
    let isolated = reach_all_for(session, &change.isolate, change.doing)?;
    let shown = reach_all_for(session, &change.show, change.doing)?;
    let hide = reach_all_for(session, &change.hide, change.doing)?;
    let mut out = if change.all {
        BTreeSet::new()
    } else {
        hidden.clone()
    };
    let mut parts: BTreeSet<Id> = BTreeSet::new();
    for r in &change.isolate {
        let p = r.split('/').next().expect("split gives one");
        parts.insert(Id::parse(p, "part")?);
    }
    for p in parts {
        for l in leaves(session, &p)? {
            if isolated.contains(&l) {
                out.remove(&l);
            } else {
                out.insert(l);
            }
        }
    }
    for l in &shown {
        out.remove(l);
    }
    out.extend(hide);
    Ok(out)
}

/// Whether `leaf` (an occurrence or a solid, as [`leaves`] writes it) is
/// hidden.
pub fn is_hidden(hidden: &BTreeSet<String>, leaf: &str) -> bool {
    hidden.contains(leaf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, fresh};
    use serde_json::json;

    /// Whether every see-through line is some body's, once.
    fn owned(g: &crate::render::Geometry) -> bool {
        let mut own: Vec<_> = g.xray_bodies.iter().map(|b| b.lines.clone()).collect();
        own.sort_by_key(|r| r.start);
        let ends = own.iter().fold(0, |at, r| {
            assert_eq!(r.start, at);
            r.end
        });
        ends == g.xray_lines.len()
    }

    /// Part `bolt` (a shank), part `plate` (a base and a boss), assembly
    /// `pair` (two bolts) and assembly `frame` (the plate and two pairs).
    fn project() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = fresh();
        let mut ok = |m: &str, v: serde_json::Value| {
            call(&mut s, m, v).unwrap_or_else(|e| panic!("{m}: {e}"));
        };
        ok("part.create", json!({"part": "bolt"}));
        ok(
            "feature.add",
            json!({"part": "bolt", "type": "cylinder", "id": "shank",
                   "params": {"radius": 2, "height": 10}}),
        );
        ok("part.create", json!({"part": "plate"}));
        ok(
            "feature.add",
            json!({"part": "plate", "type": "box", "id": "base",
                   "params": {"x": 60, "y": 30, "z": 6}}),
        );
        ok(
            "feature.add",
            json!({"part": "plate", "type": "cylinder", "id": "boss",
                   "params": {"radius": 5, "height": 4}, "placement": {"origin": [0, 0, 6]}}),
        );
        for a in ["pair", "frame"] {
            ok("part.create", json!({"part": a, "kind": "assembly"}));
        }
        for (id, x) in [("left", -8), ("right", 8)] {
            ok(
                "feature.add",
                json!({"part": "pair", "type": "instance", "id": id, "of": "bolt",
                       "placement": {"origin": [x, 0, 0]}}),
            );
        }
        ok(
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": "base", "of": "plate"}),
        );
        for (id, x) in [("p1", 15), ("p2", 45)] {
            ok(
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": id, "of": "pair",
                       "placement": {"origin": [x, 15, 6]}}),
            );
        }
        (dir, s)
    }

    fn set(xs: &[&str]) -> BTreeSet<String> {
        xs.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn references_reach_their_leaves() {
        let (_dir, mut s) = project();
        assert_eq!(
            leaves(&mut s, &Id::parse("frame", "part").unwrap()).unwrap(),
            [
                "frame/base",
                "frame/p1/left",
                "frame/p1/right",
                "frame/p2/left",
                "frame/p2/right"
            ]
        );
        assert_eq!(
            reach(&mut s, "frame/p1").unwrap(),
            ["frame/p1/left", "frame/p1/right"]
        );
        assert_eq!(reach(&mut s, "frame/p2/right").unwrap(), ["frame/p2/right"]);
        assert_eq!(reach(&mut s, "plate/boss").unwrap(), ["plate/boss"]);
        assert_eq!(
            reach(&mut s, "plate").unwrap(),
            ["plate/base", "plate/boss"]
        );
        // Nothing there, a face, a part's face.
        assert_eq!(reach(&mut s, "frame/p3").unwrap_err().code, Code::NotFound);
        assert_eq!(
            reach(&mut s, "plate/nope").unwrap_err().code,
            Code::NotFound
        );
        let face = format!("plate/base/{}", "0".repeat(32));
        assert_eq!(reach(&mut s, &face).unwrap_err().code, Code::InvalidParam);
        let deep = format!("frame/base/base/{}", "0".repeat(32));
        assert_eq!(reach(&mut s, &deep).unwrap_err().code, Code::InvalidParam);
        assert_eq!(reach(&mut s, "nopart").unwrap_err().code, Code::NotFound);
    }

    #[test]
    fn hide_show_and_isolate() {
        let (_dir, mut s) = project();
        let change = |hide: &[&str], show: &[&str], isolate: &[&str], all| Change {
            all,
            isolate: isolate.iter().map(|x| x.to_string()).collect(),
            show: show.iter().map(|x| x.to_string()).collect(),
            hide: hide.iter().map(|x| x.to_string()).collect(),
            ..Change::default()
        };
        let h = apply(
            &mut s,
            &BTreeSet::new(),
            &change(&["frame/p1"], &[], &[], false),
        )
        .unwrap();
        assert_eq!(h, set(&["frame/p1/left", "frame/p1/right"]));
        // Showing one bolt of a hidden pair leaves the other hidden.
        let h = apply(&mut s, &h, &change(&[], &["frame/p1/left"], &[], false)).unwrap();
        assert_eq!(h, set(&["frame/p1/right"]));
        // Isolating hides the rest of that assembly, and keeps what other
        // parts hide.
        let h = apply(&mut s, &h, &change(&["plate/boss"], &[], &[], false)).unwrap();
        let h = apply(&mut s, &h, &change(&[], &[], &["frame/p2"], false)).unwrap();
        assert_eq!(
            h,
            set(&[
                "frame/base",
                "frame/p1/left",
                "frame/p1/right",
                "plate/boss"
            ])
        );
        // A reference that reaches nothing changes nothing.
        let bad = apply(&mut s, &h, &change(&["frame/p9"], &[], &[], false));
        assert_eq!(bad.unwrap_err().code, Code::NotFound);
        let h = apply(&mut s, &h, &change(&[], &[], &[], true)).unwrap();
        assert!(h.is_empty());
        assert!(!is_hidden(&h, "frame/base"));
    }

    #[test]
    fn a_participants_window_hides_what_it_is_told() {
        use crate::live::{Kind, Live};
        use crate::testing::call_live;
        let (_dir, mut s) = project();
        let mut live = Live::new();
        let vis = |s: &mut Session, live: &mut Live, v: serde_json::Value| {
            call_live(s, live, None, "visibility.set", v)
        };
        // With no human, the caller's own window.
        let v = vis(&mut s, &mut live, json!({"hide": ["frame/p1"]})).unwrap();
        assert_eq!(v["hidden"], json!(["frame/p1/left", "frame/p1/right"]));
        let agent = v["participant"].as_str().unwrap().to_owned();
        // With one, the human's: an agent shows a person something.
        let human = live.hello(Kind::Human, Some("ann"), None).unwrap();
        let v = vis(&mut s, &mut live, json!({"isolate": ["frame/base"]})).unwrap();
        assert_eq!(v["participant"], json!(human));
        assert_eq!(
            live.get(&human).unwrap().to_json()["hidden"],
            json!([
                "frame/p1/left",
                "frame/p1/right",
                "frame/p2/left",
                "frame/p2/right"
            ])
        );
        let v = vis(
            &mut s,
            &mut live,
            json!({"show": ["frame/p2"], "participant": agent}),
        )
        .unwrap();
        assert_eq!(
            v["hidden"],
            json!(["frame/p1/left", "frame/p1/right"]),
            "the agent's own"
        );
        let v = vis(&mut s, &mut live, json!({"all": true})).unwrap();
        assert_eq!(v["hidden"], json!([]));
        let e = vis(&mut s, &mut live, json!({"hide": ["frame/nothing"]})).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        let e = call(&mut s, "visibility.set", json!({"hide": ["frame/p1"]})).unwrap_err();
        assert_eq!(e.code, Code::NoLiveSession);
    }

    /// Design 1838: X-ray and see-through parts are a window's, kept as
    /// its hidden set is, and references mean what they mean to Hide.
    #[test]
    fn a_window_is_see_through_where_it_is_told() {
        use crate::live::{Kind, Live};
        use crate::testing::call_live;
        let (_dir, mut s) = project();
        let mut live = Live::new();
        let xray = |s: &mut Session, live: &mut Live, v: serde_json::Value| {
            call_live(s, live, None, "xray.set", v)
        };
        // With no human, the caller's own window; asked nothing, it says
        // what is so.
        let v = xray(&mut s, &mut live, json!({})).unwrap();
        assert_eq!((&v["xray"], &v["see_through"]), (&json!(false), &json!([])));
        let agent = v["participant"].as_str().unwrap().to_owned();
        let human = live.hello(Kind::Human, Some("ann"), None).unwrap();
        let v = xray(&mut s, &mut live, json!({"on": true})).unwrap();
        assert_eq!(v["participant"], json!(human));
        assert_eq!(v["xray"], json!(true));
        // A subassembly reaches all under it, and leaves X-ray as it was.
        let v = xray(&mut s, &mut live, json!({"see_through": ["frame/p1"]})).unwrap();
        assert_eq!(v["see_through"], json!(["frame/p1/left", "frame/p1/right"]));
        assert_eq!(v["xray"], json!(true));
        let v = xray(&mut s, &mut live, json!({"solid": ["frame/p1/left"]})).unwrap();
        assert_eq!(v["see_through"], json!(["frame/p1/right"]));
        let told = live.get(&human).unwrap().to_json();
        assert_eq!(told["xray"], json!(true));
        assert_eq!(told["see_through"], json!(["frame/p1/right"]));
        assert_eq!(told["hidden"], json!([]));
        // Nothing changes unless every reference reaches something.
        for (bad, code) in [
            ("frame/nothing", Code::NotFound),
            ("plate/boss/0123456789abcdef", Code::InvalidParam),
        ] {
            let e = xray(
                &mut s,
                &mut live,
                json!({"on": false, "all_solid": true, "see_through": ["frame/p2", bad]}),
            )
            .unwrap_err();
            assert_eq!(e.code, code, "{e:?}");
            assert!(!e.message.contains("hid"), "{e:?}");
            assert_eq!(live.get(&human).unwrap().to_json(), told);
        }
        // The agent's own window, when it is named; another's stays.
        let v = xray(
            &mut s,
            &mut live,
            json!({"see_through": ["frame/base"], "participant": agent}),
        )
        .unwrap();
        assert_eq!(v["see_through"], json!(["frame/base"]));
        assert_eq!(live.get(&human).unwrap().to_json(), told);
        // Everything solid, then what is named: X-ray is its own switch.
        let v = xray(
            &mut s,
            &mut live,
            json!({"all_solid": true, "see_through": ["frame/base"]}),
        )
        .unwrap();
        assert_eq!(v["see_through"], json!(["frame/base"]));
        assert_eq!(v["xray"], json!(true));
        let e = call(&mut s, "xray.set", json!({"on": true})).unwrap_err();
        assert_eq!(e.code, Code::NoLiveSession);
    }

    /// A see-through part that is deleted stays in the set and does
    /// nothing: others still change, and it goes with everything solid.
    #[test]
    fn a_deleted_part_stays_see_through_and_does_nothing() {
        use crate::live::Live;
        use crate::testing::call_live;
        let (_dir, mut s) = project();
        let mut live = Live::new();
        let mut ask = |s: &mut Session, method: &str, v: serde_json::Value| {
            call_live(s, &mut live, None, method, v).unwrap()
        };
        ask(&mut s, "xray.set", json!({"see_through": ["frame/base"]}));
        ask(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "base"}),
        );
        let v = ask(
            &mut s,
            "xray.set",
            json!({"see_through": ["frame/p2/left"]}),
        );
        assert_eq!(v["see_through"], json!(["frame/base", "frame/p2/left"]));
        let v = ask(&mut s, "xray.set", json!({"solid": ["frame/p2"]}));
        assert_eq!(v["see_through"], json!(["frame/base"]));
        let v = ask(&mut s, "xray.set", json!({"all_solid": true}));
        assert_eq!(v["see_through"], json!([]));
    }

    #[test]
    fn renders_leave_out_what_is_hidden() {
        use crate::live::{Kind, Live};
        use crate::testing::render_pixels;
        let (dir, mut s) = project();
        let r = dir.path();
        let small = json!({"part": "frame", "width": 64, "height": 48});
        let mut without = small.clone();
        without["hidden"] = json!(["frame/p1", "frame/p2"]);
        let plate_only = render_pixels(r, Session::open(r).unwrap(), without);
        let all = render_pixels(r, Session::open(r).unwrap(), small.clone());
        assert_ne!(plate_only, all);
        // The same as an assembly that never placed the pairs.
        for p in ["p1", "p2"] {
            call(&mut s, "feature.delete", json!({"part": "frame", "id": p})).unwrap();
        }
        drop(s);
        assert_eq!(
            render_pixels(r, Session::open(r).unwrap(), small.clone()),
            plate_only
        );
        // A render leaves out what the caller's window hides.
        let mut live = Live::new();
        let human = live.hello(Kind::Human, Some("ann"), None).unwrap();
        let mut slot = Some(Session::open(r).unwrap());
        let mut ask = |me: Option<&str>, m: &str, v: serde_json::Value| {
            let req = crate::proto::Request::from_rpc(m, Some(v)).unwrap();
            crate::server::handle_safely(&mut slot, Some(&mut live), me, r, req).unwrap()
        };
        ask(None, "visibility.set", json!({"hide": ["frame/base"]}));
        let a = ask(Some(&human), "render", small.clone());
        let mut empty = small;
        empty["hidden"] = json!(["frame"]);
        let b = ask(None, "render", empty);
        assert_eq!(a.binary, b.binary, "nothing left to draw either way");
    }

    #[test]
    fn an_agents_render_leaves_out_what_its_hide_hid_for_the_human() {
        use crate::live::{Kind, Live};
        let (dir, s) = project();
        let r = dir.path();
        drop(s);
        let small = json!({"part": "frame", "width": 64, "height": 48});
        let mut without = small.clone();
        without["hidden"] = json!(["frame/p1"]);
        let mut live = Live::new();
        let human = live.hello(Kind::Human, Some("ann"), None).unwrap();
        let mut slot = Some(Session::open(r).unwrap());
        let mut ask = |me: Option<&str>, m: &str, v: serde_json::Value| {
            let req = crate::proto::Request::from_rpc(m, Some(v)).unwrap();
            crate::server::handle_safely(&mut slot, Some(&mut live), me, r, req).unwrap()
        };
        let all = ask(None, "render", small.clone()).binary;
        let want = ask(None, "render", without).binary;
        assert_ne!(all, want);
        // #137: with a window open, the agent's hide goes to its human...
        let v = ask(None, "visibility.set", json!({"hide": ["frame/p1"]}));
        assert_eq!(v.result["participant"], human.as_str());
        // ...and the agent's next render leaves out what it hid.
        assert_eq!(ask(None, "render", small).binary, want);
    }

    #[test]
    fn a_render_says_what_a_windows_hides_left_out() {
        use crate::live::{Kind, Live};
        let (dir, s) = project();
        let r = dir.path();
        drop(s);
        let mut live = Live::new();
        let human = live.hello(Kind::Human, Some("ann"), None).unwrap();
        let mut slot = Some(Session::open(r).unwrap());
        let mut ask = |m: &str, v: serde_json::Value| {
            let req = crate::proto::Request::from_rpc(m, Some(v)).unwrap();
            crate::server::handle_safely(&mut slot, Some(&mut live), None, r, req).unwrap()
        };
        // An agent's hide goes to Ann's window: a bolt of the pair.
        ask("visibility.set", json!({"hide": ["pair/left"]}));
        let small = |part: &str| json!({"part": part, "width": 64, "height": 48});
        let w = ask("render", small("pair")).result["warnings"].clone();
        assert_eq!(w[0]["code"], "render_window_hides", "{w}");
        assert_eq!(w[0]["participant"], human.as_str());
        assert_eq!(w[0]["refs"], json!(["pair/left"]));
        let message = w[0]["message"].as_str().unwrap();
        assert!(
            message.contains("ann's window hides: pair/left"),
            "{message}"
        );
        // The pair's hides are keyed under it: the frame draws every bolt.
        assert!(ask("render", small("frame")).result["warnings"].is_null());
        // Given a hidden set, even an empty one, nothing comes from a window.
        let mut all = small("pair");
        all["hidden"] = json!([]);
        assert!(ask("render", all).result["warnings"].is_null());
    }

    /// Design 1838: X-ray in a render is what the request asks for.
    #[test]
    fn a_render_is_see_through_where_it_is_asked() {
        let (dir, s) = project();
        let r = dir.path();
        drop(s);
        let mut live = crate::live::Live::new();
        let mut slot = Some(Session::open(r).unwrap());
        let mut png = |v: serde_json::Value| {
            let mut ask = json!({"part": "frame", "width": 160, "height": 120});
            ask.as_object_mut()
                .unwrap()
                .extend(v.as_object().unwrap().clone());
            let req = crate::proto::Request::from_rpc("render", Some(ask)).unwrap();
            let live = Some(&mut live);
            crate::server::handle_safely(&mut slot, live, None, r, req).map(|a| a.binary)
        };
        let plain = png(json!({})).unwrap();
        let xray = png(json!({"xray": true})).unwrap();
        assert_ne!(plain, xray);
        // Every part see-through is X-ray; a sub-assembly is all under it.
        let whole = png(json!({"see_through": ["frame"]})).unwrap();
        assert_eq!(whole, xray);
        let pair = png(json!({"see_through": ["frame/p1"]})).unwrap();
        let both = png(json!({"see_through": ["frame/p1/left", "frame/p1/right"]})).unwrap();
        assert_eq!(pair, both);
        assert!(pair != plain && pair != xray);
        // Nothing it can't find, nor a face, and never a flat pattern.
        let e = png(json!({"see_through": ["frame/nope"]})).unwrap_err();
        assert_eq!(e.code, crate::error::Code::NotFound);
        assert!(e.message.contains("see-through"), "{e}");
        for v in [json!({"xray": true}), json!({"see_through": ["frame"]})] {
            let mut flat = v.clone();
            flat["flat"] = json!("");
            let e = png(flat).unwrap_err();
            assert_eq!(e.code, crate::error::Code::InvalidParam, "{v}: {e}");
        }
    }

    #[test]
    fn a_highlight_keeps_its_part_solid_in_a_renders_x_ray() {
        let (_dir, mut s) = project();
        let face = {
            let v = call(
                &mut s,
                "inspect",
                json!({"part": "bolt", "feature": "shank"}),
            )
            .unwrap();
            let name = v["bodies"][0]["faces"][0]["name"].as_str().unwrap();
            format!("frame/p1/left/shank/{name}")
        };
        let mut scene = |xray: bool, through: &[&str], highlight: &[&str]| {
            let mut ask = crate::scene::RenderAsk::pick(
                "frame",
                crate::view::frame(
                    [0.0; 3],
                    [1.0; 3],
                    crate::view::StandardView::Iso,
                    crate::view::DEFAULT_PROJECTION,
                ),
                Vec::new(),
                Default::default(),
            );
            ask.pick = false;
            ask.xray = xray;
            ask.see_through = set(through);
            ask.highlight = highlight.iter().map(|h| h.to_string()).collect();
            crate::scene::render_scene(&mut s, None, Vec::new(), ask)
                .unwrap()
                .g
        };
        let all = scene(false, &[], &[]);
        let (faces, edges) = (all.triangles.len(), all.lines.len());
        assert!(all.xray.is_empty() && all.xray_lines.is_empty());
        let g = scene(true, &[], &[]);
        assert!(g.triangles.is_empty() && g.lines.is_empty());
        assert_eq!((g.xray.len(), g.xray_lines.len()), (faces, edges));
        assert!(owned(&g));
        // The bolt pointed at is solid whole, and no other.
        let g = scene(true, &[], &[&face]);
        let one = scene(false, &["frame/p1/left"], &[]);
        assert_eq!(g.triangles.len(), one.xray.len());
        assert_eq!(g.xray.len(), faces - one.xray.len());
        assert_eq!(g.lines.len(), one.xray_lines.len());
        // Asked for by name it is see-through, but for the face itself.
        let g = scene(true, &["frame/p1/left"], &[&face]);
        assert!(!g.triangles.is_empty() && g.triangles.len() < one.xray.len());
        assert_eq!(g.triangles.len() + g.xray.len(), faces);
        assert!(g.triangles.iter().all(|t| t.color == crate::render::NOTE));
    }

    /// A whole occurrence pointed at is painted, X-ray or not, and solid
    /// in X-ray; a sub-assembly's reference is all it places.
    #[test]
    fn a_highlight_of_an_occurrence_paints_it_and_keeps_it_solid() {
        use crate::render::{CHANGED, Geometry, NOTE, Rgb};
        let (_dir, mut s) = project();
        let face = {
            let ask = json!({"part": "bolt", "feature": "shank"});
            let v = call(&mut s, "inspect", ask).unwrap();
            let name = v["bodies"][0]["faces"][0]["name"].as_str().unwrap();
            format!("frame/p1/left/shank/{name}")
        };
        let camera = crate::view::frame(
            [0.0; 3],
            [1.0; 3],
            crate::view::StandardView::Iso,
            crate::view::DEFAULT_PROJECTION,
        );
        let mut scene =
            |xray: bool, through: &[&str], highlight: &[&str], shown: &[&str]| -> Geometry {
                let mut ask = crate::scene::RenderAsk::pick(
                    "frame",
                    camera.clone(),
                    Vec::new(),
                    Default::default(),
                );
                (ask.pick, ask.xray, ask.labels) = (false, xray, true);
                ask.see_through = set(through);
                ask.highlight = highlight.iter().map(|h| h.to_string()).collect();
                let shown = (shown.iter())
                    .map(|e| crate::live::Highlight {
                        entities: vec![crate::entity::EntityRef::parse(e).unwrap()],
                        style: crate::live::Style::Changed,
                        label: Some("new".into()),
                    })
                    .collect();
                crate::scene::render_scene(&mut s, None, shown, ask)
                    .unwrap()
                    .g
            };
        let painted = |g: &Geometry, c: Rgb| g.triangles.iter().filter(|t| t.color == c).count();
        let all = scene(false, &[], &[], &[]);
        let faces = all.triangles.len();
        assert_eq!(painted(&all, NOTE), 0);
        let one = scene(false, &["frame/p1/left"], &[], &[]).xray.len();
        let both = scene(false, &["frame/p1/left", "frame/p1/right"], &[], &[])
            .xray
            .len();
        assert!(one > 0 && both == 2 * one && both < faces);
        // Painted whole, the rest as ever, and labelled once.
        let g = scene(false, &[], &["frame/p1/left"], &[]);
        assert_eq!((painted(&g, NOTE), g.triangles.len()), (one, faces));
        assert_eq!(g.lines.len(), all.lines.len());
        assert_eq!(g.labels.len(), 1);
        assert_eq!(g.labels[0].text, "p1/left");
        // In X-ray it alone is solid, its lines too.
        let g = scene(true, &[], &["frame/p1/left"], &[]);
        assert_eq!((painted(&g, NOTE), g.triangles.len()), (one, one));
        assert_eq!(g.xray.len(), faces - one);
        assert!(!g.lines.is_empty() && !g.xray_lines.is_empty());
        // A sub-assembly's reference: all under it, labelled once.
        let g = scene(true, &[], &["frame/p1"], &[]);
        assert_eq!((painted(&g, NOTE), g.triangles.len()), (both, both));
        assert_eq!(g.labels.len(), 1);
        // A participant's, with its style and label; the nearer wins.
        let g = scene(true, &[], &["frame/p1"], &["frame/p1/left"]);
        assert_eq!((painted(&g, NOTE), painted(&g, CHANGED)), (one, one));
        assert!(g.labels.iter().any(|l| l.text == "new"));
        // A face's own mark goes over it.
        let g = scene(true, &[], &["frame/p1/left"], &[&face]);
        let on = painted(&g, CHANGED);
        assert!(on > 0 && painted(&g, NOTE) + on == one);
        // Asked for by name it is see-through all the same, in its colour.
        let g = scene(true, &["frame/p1/left"], &["frame/p1/left"], &[]);
        assert!(g.triangles.is_empty());
        let clear = |t: &&crate::render::Glass| t.triangle.color == NOTE;
        assert_eq!(g.xray.iter().filter(clear).count(), one);
    }

    /// A tapped hole's rings and a hidden solid follow their body.
    #[test]
    fn rings_go_with_their_glass_and_hides_stay_hidden() {
        let (_dir, mut s) = fresh();
        for (m, v) in [
            ("part.create", json!({"part": "p"})),
            (
                "feature.add",
                json!({"part": "p", "type": "box", "id": "b",
                       "params": {"x": 20, "y": 20, "z": 10}}),
            ),
            (
                "feature.add",
                json!({"part": "p", "type": "box", "id": "far",
                       "params": {"x": 5, "y": 5, "z": 5}, "placement": {"origin": [40, 0, 0]}}),
            ),
            (
                "feature.add",
                json!({"part": "p", "type": "point", "id": "c", "by": "coordinates",
                       "coordinates": ["10 mm", "10 mm", "10 mm"]}),
            ),
            (
                "feature.add",
                json!({"part": "p", "type": "hole", "id": "h", "targets": ["b"], "places": {"a": {"at": {"feature": "c"}}},
                       "spec": "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG"}),
            ),
        ] {
            call(&mut s, m, v.clone()).unwrap_or_else(|e| panic!("{m} {v}: {e}"));
        }
        let rings = |lines: &[crate::render::Line]| {
            (lines.iter())
                .filter(|l| l.dash && l.color == crate::render::THREAD)
                .count()
        };
        let mut scene = |through: &[&str], hidden: &[&str]| {
            let camera = crate::view::frame(
                [0.0; 3],
                [1.0; 3],
                crate::view::StandardView::Iso,
                crate::view::DEFAULT_PROJECTION,
            );
            let mut ask = crate::scene::RenderAsk::pick("p", camera, Vec::new(), set(hidden));
            (ask.pick, ask.threads) = (false, true);
            ask.see_through = set(through);
            crate::scene::render_scene(&mut s, None, Vec::new(), ask)
                .unwrap()
                .g
        };
        let g = scene(&["p/far"], &[]);
        assert_eq!((rings(&g.lines), rings(&g.xray_lines)), (2, 0));
        let g = scene(&["p/b"], &[]);
        assert_eq!((rings(&g.lines), rings(&g.xray_lines)), (0, 2));
        assert!(owned(&g), "the thread's rings too");
        assert_eq!(g.triangles.len(), 12, "the far box, solid");
        let g = scene(&["p/b"], &["p/b"]);
        assert!(g.xray.is_empty() && g.xray_lines.is_empty());
    }

    #[test]
    fn a_render_names_at_most_twenty_see_through_parts() {
        use crate::live::CadLive;
        let leaves: BTreeSet<String> = (0..25).map(|i| format!("big/i{i:02}")).collect();
        let parts = [Id::parse("big", "part").unwrap()];
        let mut live = crate::live::Live::new();
        let id = (live.hello(crate::live::Kind::Human, Some("ann"), None)).unwrap();
        live.set_xray(&id, false, leaves).unwrap();
        let w = crate::scene::WindowXray::of(live.get(&id).unwrap(), &id);
        let v = crate::scene::window_xray(&w, &parts).unwrap();
        assert_eq!(v["refs"].as_array().unwrap().len(), 20);
        assert_eq!(v["more"], 5);
        assert!(v["message"].as_str().unwrap().contains(" and 5 more; name"));
    }

    /// With two people about, whose window a render means isn't known: it
    /// draws, and says nothing until one is named.
    #[test]
    fn a_plain_render_with_two_people_says_nothing_of_x_ray() {
        use crate::live::{CadLive, Kind, Live};
        let (dir, s) = project();
        let r = dir.path();
        drop(s);
        let mut live = Live::new();
        let ann = live.hello(Kind::Human, Some("ann"), None).unwrap();
        live.hello(Kind::Human, Some("bob"), None).unwrap();
        live.set_xray(&ann, true, BTreeSet::new()).unwrap();
        let mut slot = Some(Session::open(r).unwrap());
        let mut ask = |me: Option<&str>, m: &str, v: serde_json::Value| {
            let req = crate::proto::Request::from_rpc(m, Some(v)).unwrap();
            crate::server::handle_safely(&mut slot, Some(&mut live), me, r, req).unwrap()
        };
        let small = json!({"part": "frame", "width": 64, "height": 48});
        let plain = ask(None, "render", small.clone());
        assert!(plain.result["warnings"].is_null(), "{}", plain.result);
        assert!(plain.binary.is_some_and(|b| !b.is_empty()));
        // Named, a render is from that person's camera.
        ask(
            Some(&ann),
            "camera.set",
            json!({"view": "iso", "part": "frame"}),
        );
        let mut named = small;
        named["participant"] = json!(ann);
        let named = ask(None, "render", named);
        let w = &named.result["warnings"];
        assert_eq!(w[0]["code"], "render_window_xray", "{w}");
        assert_eq!(w[0]["participant"], ann.as_str());
    }

    #[test]
    fn a_plain_render_says_the_window_is_in_x_ray() {
        use crate::live::{Kind, Live};
        let (dir, s) = project();
        let r = dir.path();
        drop(s);
        let mut live = Live::new();
        let human = live.hello(Kind::Human, Some("ann"), None).unwrap();
        let mut slot = Some(Session::open(r).unwrap());
        let mut ask = |m: &str, v: serde_json::Value| {
            let req = crate::proto::Request::from_rpc(m, Some(v)).unwrap();
            crate::server::handle_safely(&mut slot, Some(&mut live), None, r, req).unwrap()
        };
        let small = |part: &str| json!({"part": part, "width": 64, "height": 48});
        let plain = ask("render", small("frame"));
        assert!(plain.result["warnings"].is_null());
        ask("xray.set", json!({"on": true}));
        let a = ask("render", small("frame"));
        assert_eq!(a.binary, plain.binary, "never in the picture");
        let w = &a.result["warnings"];
        assert_eq!(w[0]["code"], "render_window_xray", "{w}");
        assert_eq!(w[0]["participant"], human.as_str());
        assert_eq!((&w[0]["xray"], &w[0]["refs"]), (&json!(true), &json!(null)));
        let message = w[0]["message"].as_str().unwrap();
        assert!(message.contains("ann's window is in X-ray"), "{message}");
        assert!(message.contains("--xray"), "{message}");
        // Asked for either way, there is nothing to say.
        for v in [json!({"xray": true}), json!({"see_through": ["frame/p1"]})] {
            let mut asked = small("frame");
            asked
                .as_object_mut()
                .unwrap()
                .extend(v.as_object().unwrap().clone());
            assert!(ask("render", asked).result["warnings"].is_null(), "{v}");
        }
        // A part made see-through by hand, in what is drawn and not.
        ask(
            "xray.set",
            json!({"on": false, "see_through": ["frame/p1"]}),
        );
        let w = ask("render", small("frame")).result["warnings"].clone();
        assert_eq!(w[0]["refs"], json!(["frame/p1/left", "frame/p1/right"]));
        assert_eq!(w[0]["xray"], json!(false));
        assert!(w[0]["message"].as_str().unwrap().contains("--see-through"));
        assert!(ask("render", small("pair")).result["warnings"].is_null());
        ask("xray.set", json!({"all_solid": true}));
        assert!(ask("render", small("frame")).result["warnings"].is_null());
    }

    #[test]
    fn a_render_names_at_most_twenty_of_a_windows_hides() {
        let hidden: BTreeSet<String> = (0..25).map(|i| format!("big/i{i:02}")).collect();
        let parts = [Id::parse("big", "part").unwrap()];
        let w = crate::scene::window_hides(&hidden, &parts, "h1", "ann").unwrap();
        assert_eq!(w["refs"].as_array().unwrap().len(), 20);
        assert_eq!(w["more"], 5);
        assert!(
            w["message"]
                .as_str()
                .unwrap()
                .ends_with("and 5 more; render with --hidden '' to draw everything")
        );
        let small = [Id::parse("small", "part").unwrap()];
        assert!(crate::scene::window_hides(&hidden, &small, "h1", "ann").is_none());
    }
}
