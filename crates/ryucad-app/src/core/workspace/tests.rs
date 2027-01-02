use super::route::Effect;
use super::*;
use std::collections::BTreeSet;

/// A body of an inspect answer: faces by name and origin, edges by the
/// faces they bound.
fn body(solid: &str, faces: &[(&str, &str)], edges: &[(&str, [&str; 2])]) -> Value {
    json!({
        "solid": solid,
        "faces": faces.iter().map(|(n, f)| json!({"name": n, "origin": {"feature": f}}))
            .collect::<Vec<_>>(),
        "edges": edges.iter().map(|(n, fs)| json!({"name": n, "faces": fs}))
            .collect::<Vec<_>>(),
    })
}

#[test]
fn a_shells_rims_are_the_edges_between_made_and_unmade_faces() {
    let key = ("p".to_owned(), "sh".to_owned());
    // An open shell: walls `w1`, `w2` and floor `fl` the shell made, the
    // outside `o1`, `o2` the box's, the opening's edges `r1`, `r2`
    // between them; `e1` joins two made faces, `e2` two unmade ones.
    let open = body(
        "b",
        &[
            ("w1", "sh"),
            ("w2", "sh"),
            ("fl", "sh"),
            ("o1", "b"),
            ("o2", "b"),
        ],
        &[
            ("r1", ["w1", "o1"]),
            ("r2", ["o2", "w2"]),
            ("e1", ["w1", "fl"]),
            ("e2", ["o1", "o2"]),
        ],
    );
    // A closed shell: its cavity's faces meet only each other.
    let cavity = body(
        "c",
        &[("i1", "sh"), ("i2", "sh"), ("o3", "c")],
        &[("e3", ["i1", "i2"]), ("e4", ["o3", "o3"])],
    );
    // A body the shell made nothing of.
    let other = body("d", &[("x", "d")], &[("e5", ["x", "x"])]);
    let v = json!({"bodies": [open, cavity, other]});
    let m = Made::from_inspect(&key, "r1", &v);
    let names = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<BTreeSet<_>>();
    let b = ("p".to_owned(), "b".to_owned());
    let c = ("p".to_owned(), "c".to_owned());
    assert_eq!(m.faces[&b], names(&["w1", "w2", "fl"]));
    assert_eq!(m.faces[&c], names(&["i1", "i2"]));
    assert!(!m.faces.contains_key(&("p".to_owned(), "d".to_owned())));
    assert_eq!(m.rims[&b], names(&["r1", "r2"]));
    // The cavity has no opening, so no rim.
    assert!(!m.rims.contains_key(&c));
    assert_eq!(m.rims.len(), 1);
    assert_eq!((m.feature, m.revision.as_str()), (key, "r1"));
    assert!(m.lines.is_empty() && m.walls.is_empty());
}

#[test]
fn a_fills_sides_a_sews_seams_and_a_thickens_walls_are_found_by_origin() {
    let names = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<BTreeSet<_>>();
    let edge = |n: &str, origin: Value| json!({"name": n, "faces": ["a"], "origin": origin});
    // A fill: its patch and its sides, laminar, from its own origins.
    let fill = json!({"bodies": [{"solid": "f",
        "faces": [{"name": "a", "origin": {"feature": "f", "fill": "patch"}}],
        "edges": [edge("s1", json!({"feature": "f", "side": 0})),
                  edge("s2", json!({"feature": "f", "side": 1, "piece": 0})),
                  edge("i1", json!({"feature": "f"}))]}]});
    let m = Made::from_inspect(&("p".into(), "f".into()), "r", &fill);
    let f = ("p".to_owned(), "f".to_owned());
    assert_eq!(m.faces[&f], names(&["a"]));
    assert_eq!(m.lines[&f], names(&["s1", "s2"]));
    // A sew: the sheets' faces keep their own origins, only the edges
    // it sewed are its.
    let sew = json!({"bodies": [{"solid": "sw",
        "faces": [{"name": "a", "origin": {"feature": "top"}}],
        "edges": [edge("e1", json!({"feature": "sw", "sewn": ["x", "y"]})),
                  edge("e2", json!({"feature": "top"}))]}]});
    let m = Made::from_inspect(&("p".into(), "sw".into()), "r", &sew);
    let sw = ("p".to_owned(), "sw".to_owned());
    assert!(m.faces.is_empty());
    assert_eq!(m.lines[&sw], names(&["e1"]));
    // A thicken: its walls apart from its sides' faces.
    let thicken = json!({"bodies": [{"solid": "t",
        "faces": [{"name": "w", "origin": {"feature": "t", "wall_of": ["e"]}},
                  {"name": "s", "origin": {"feature": "t", "front_of": "a"}}],
        "edges": []}]});
    let m = Made::from_inspect(&("p".into(), "t".into()), "r", &thicken);
    let t = ("p".to_owned(), "t".to_owned());
    assert_eq!(m.faces[&t], names(&["w", "s"]));
    assert_eq!(m.walls[&t], names(&["w"]));
}

#[test]
fn a_tweaks_made_faces_are_the_faces_it_modified() {
    let key = ("p".to_owned(), "m".to_owned());
    // The tweak's own inspect: every face keeps its origin, the box's.
    let v = json!({"bodies": [{"feature": "m", "solid": "b",
        "faces": [{"name": "t", "origin": {"feature": "b"}},
                  {"name": "s", "origin": {"feature": "b"}}],
        "edges": [{"name": "e", "faces": ["t", "s"]}]}],
        "move_face": {"modified": {"faces": 1, "edges": 1, "vertices": 0,
                                   "references": ["p/b/e", "p/b/t"]}}});
    let m = Made::from_inspect(&key, "r1", &v);
    let b = ("p".to_owned(), "b".to_owned());
    assert_eq!(m.faces[&b], BTreeSet::from(["t".to_owned()]));
    assert!(m.rims.is_empty());
}

#[test]
fn a_deletes_made_faces_are_the_hosts_it_healed_and_what_it_made() {
    let key = ("p".to_owned(), "x".to_owned());
    let v = json!({"bodies": [{"feature": "x", "solid": "b",
        "faces": [{"name": "t", "origin": {"feature": "b"}},
                  {"name": "c", "origin": {"feature": "x"}},
                  {"name": "s", "origin": {"feature": "b"}}],
        "edges": []}],
        "delete_face": {
            "modified": {"faces": 1, "edges": 0, "vertices": 0, "references": ["p/b/t"]},
            "created": {"faces": 1, "edges": 0, "vertices": 0, "references": ["p/b/c"]},
            "deleted": {"faces": 2, "edges": 0, "vertices": 0,
                        "references": ["p/b/h1", "p/b/h2"]}}});
    let m = Made::from_inspect(&key, "r1", &v);
    let b = ("p".to_owned(), "b".to_owned());
    assert_eq!(
        m.faces[&b],
        BTreeSet::from(["c".to_owned(), "t".to_owned()])
    );
    assert!(m.rims.is_empty() && m.lines.is_empty() && m.walls.is_empty());
}

/// An answer as the link gives one.
fn answered(result: Value) -> Result<Answer> {
    Ok(Answer {
        result,
        binary: None,
        raw: None,
    })
}

/// Design 541's typed handles: a form answer opens the form it was asked
/// for, in the forms sub-state, with nothing left for the workspace.
#[test]
fn a_form_answer_reaches_the_forms_that_asked() {
    let mut forms = forms::Forms {
        form_for: Some(("p".to_owned(), "f1".to_owned())),
        ..Default::default()
    };
    let show = json!({"id": "f1", "type": "box", "revision": "1", "params": {"width": "10 mm"}});
    let mut fx = Effects::default();
    forms.answer(
        forms::Asked::Form("p".to_owned(), "f1".to_owned(), None),
        answered(show),
        &Model::default(),
        &crate::core::pdm::States::default(),
        &mut fx,
    );
    let f = forms.form.expect("the form asked for opens");
    assert_eq!(
        (f.part.as_str(), f.feature.as_str(), f.ty.as_str()),
        ("p", "f1", "box")
    );
    assert!(fx.recorded().is_empty(), "{:?}", fx.recorded());
}

/// A part's report asked at a revision the window no longer draws is
/// dropped, and the part asked for again at the one it draws: the model
/// records the ask, the workspace sends it.
#[test]
fn a_stale_rebuild_answer_asks_the_part_again() {
    let mut model = Model::default();
    model.loading.insert("p".to_owned());
    let mut fx = Effects::default();
    model.answer(
        model::Asked::Rebuild("p".to_owned(), Some("draft:ann".to_owned())),
        answered(json!({"parts": [{"part": "p"}]})),
        Some(None),
        &mut fx,
    );
    assert!(!model.loading.contains("p"));
    assert!(
        matches!(fx.recorded(), [Effect::Then(Then::AskPart(p))] if p == "p"),
        "{:?}",
        fx.recorded()
    );
}

/// The doctor's report, answered while another was wanted, asks again
/// once taken: the session records it, as `answered` did after `answer`.
#[test]
fn a_doctor_answer_wanted_again_asks_again() {
    let mut session = session::Session {
        doctor_waiting: true,
        doctor_again: true,
        ..Default::default()
    };
    let mut fx = Effects::default();
    session.answer(
        session::Asked::Doctor,
        answered(json!({"findings": []})),
        "me",
        &mut fx,
    );
    assert!(!session.doctor_waiting && !session.doctor_again);
    assert!(
        matches!(fx.recorded(), [Effect::Then(Then::Diagnose)]),
        "{:?}",
        fx.recorded()
    );
}

/// Design 541: an answer for what a sub-state no longer shows is dropped,
/// and leaves the workspace nothing to do.
#[test]
fn an_answer_for_a_closed_sub_state_is_dropped() {
    // The panel moved on to another feature before the answer came.
    let mut forms = forms::Forms {
        form_for: Some(("p".to_owned(), "f2".to_owned())),
        ..Default::default()
    };
    let show = json!({"id": "f1", "type": "box", "revision": "1"});
    let mut fx = Effects::default();
    forms.answer(
        forms::Asked::Form("p".to_owned(), "f1".to_owned(), None),
        answered(show),
        &Model::default(),
        &crate::core::pdm::States::default(),
        &mut fx,
    );
    assert!(forms.form.is_none());
    assert!(fx.recorded().is_empty(), "{:?}", fx.recorded());
    // The parameter panel closed: its part's list is dropped.
    let mut parameters = parameters::Parameters::default();
    let mut fx = Effects::default();
    parameters.answer(
        parameters::Asked::Params("p".to_owned(), None),
        answered(json!({"parameters": []})),
        "mm",
        &mut fx,
    );
    assert!(parameters.params.is_none());
    assert!(fx.recorded().is_empty(), "{:?}", fx.recorded());
}

/// A failure no arm of a sub-state takes is the workspace's to show.
#[test]
fn a_failure_no_sub_state_takes_is_left_to_the_workspace() {
    let mut pdm = pdm::Pdm::default();
    let mut fx = Effects::default();
    pdm.answer(
        pdm::Asked::States,
        Err(Error::new(Code::Daemon, "gone")),
        &mut fx,
    );
    assert!(
        matches!(fx.recorded(), [Effect::Fail(e)] if e.message == "gone"),
        "{:?}",
        fx.recorded()
    );
}

/// Design 541: `Workspace::answer` only routes. Every arm but a
/// proposal's and a quiet request's hands the answer to the sub-state
/// that asked and does nothing else.
#[test]
fn the_workspace_answers_only_by_routing() {
    let src = include_str!("mod.rs");
    let start = src
        .find("    fn answer(&mut self, why: Route, answer: Result<Answer>)")
        .expect("Workspace::answer");
    let body = &src[start..];
    let body = &body[..body.find("\n    }\n").expect("its end")];
    let mut arms: Vec<String> = Vec::new();
    for line in body.lines() {
        // The match ends where `apply` follows it.
        if line == "        }" {
            break;
        }
        if line.starts_with("            Route::") {
            arms.push(line.trim().to_owned());
        } else if let Some(arm) = arms.last_mut() {
            arm.push_str(line.trim());
        }
    }
    assert_eq!(arms.len(), 16, "{arms:#?}");
    for arm in arms {
        if arm.starts_with("Route::Proposal") || arm.starts_with("Route::Quiet") {
            continue;
        }
        let compact: String = arm.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            compact.contains(".answer(a,answer,") && !compact.contains(';'),
            "an arm of Workspace::answer that does more than route: {arm}"
        );
    }
}

/// A part a notification named while its report was on its way is
/// asked again once the report comes, once (#849).
#[test]
fn a_part_changed_while_asked_is_asked_again_once() {
    let mut model = Model::default();
    model.loading.insert("p".to_owned());
    model.again.insert("p".to_owned());
    let mut fx = Effects::default();
    model.answer(
        model::Asked::Rebuild("p".to_owned(), None),
        answered(json!({"parts": [{"part": "p"}]})),
        Some(None),
        &mut fx,
    );
    assert!(model.again.is_empty());
    assert!(
        matches!(fx.recorded(),
                 [Effect::Then(Then::PartChanged(_)), Effect::Then(Then::AskPart(p))] if p == "p"),
        "{:?}",
        fx.recorded()
    );
}

/// Appearance asked for again while a reading was on its way is asked
/// once that reading comes (#849).
#[test]
fn an_appearance_wanted_again_asks_again() {
    let mut view = view::View {
        looks_waiting: true,
        looks_again: true,
        looks_asked: 1,
        ..Default::default()
    };
    let mut fx = Effects::default();
    view.answer(
        view::Asked::Appearance(1),
        answered(json!({"bodies": []})),
        &mut fx,
    );
    assert!(!view.looks_waiting && !view.looks_again);
    assert!(
        matches!(
            fx.recorded().last(),
            Some(Effect::Then(Then::ReadAppearance))
        ),
        "{:?}",
        fx.recorded()
    );
}

/// The part list may name a new part before `model.changed` does: its
/// colours are read all the same, and each time after, if it is shown;
/// a part known and not shown has none read (#2612).
#[test]
fn a_part_listed_before_it_is_named_has_its_colours_read() {
    let mut model = Model::default();
    let mut list = |parts: &[(&str, Value)], shown: &[&str]| {
        let one = |(id, v): &(&str, Value)| ((*id).to_owned(), Listed::from_json(v));
        model.listed.extend(parts.iter().map(one));
        model.model_parts = shown.iter().map(|s| (*s).to_owned()).collect();
        std::mem::take(&mut model)
    };
    let first = list(
        &[
            ("shown", json!({})),
            ("other", json!({})),
            ("unread", json!({"error": {"code": "invalid_file"}})),
        ],
        &["shown"],
    );
    let mut view = view::View {
        looks_waiting: true,
        looks_asked: 1,
        ..Default::default()
    };
    let changed = |part: &str| json!({"parts": [{"part": part, "features": []}], "removed": []});
    assert!(
        view.looks_may_change(&changed("other"), &first),
        "none came yet"
    );
    let read = json!({"solids": [], "revisions": {"shown": "r1"}, "warnings": []});
    view.answer(
        view::Asked::Appearance(1),
        answered(read),
        &mut Effects::default(),
    );
    assert!(!view.looks_may_change(&changed("other"), &first));
    for part in ["shown", "new", "unread"] {
        assert!(view.looks_may_change(&changed(part), &first), "{part}");
    }
    for params in [
        json!({"parts": [], "removed": ["other"]}),
        json!({"parts": [{"part": "other", "error": {"code": "invalid_file"}}]}),
        json!({"parts": [{"part": "other", "kind": "assembly"}]}),
    ] {
        assert!(view.looks_may_change(&params, &first), "{params}");
    }
    // `late` is listed, and shown, though that reading didn't reach it:
    // read when it is named, and when it is coloured again.
    let known = [
        ("shown", json!({})),
        ("late", json!({})),
        ("aside", json!({})),
    ];
    let second = list(&known, &["shown", "late"]);
    for _ in 0..2 {
        assert!(view.looks_may_change(&changed("late"), &second));
    }
    assert!(!view.looks_may_change(&changed("aside"), &second));
}

/// Every part's drawings, and the tile's list, wanted again while a
/// reading was on its way, are asked once it comes (#849).
#[test]
fn drawing_lists_wanted_again_ask_again() {
    let mut tile = crate::core::drawings::Tile {
        drawn_waiting: true,
        drawn_again: true,
        list_waiting: true,
        list_again: true,
        ..Default::default()
    };
    let mut fx = Effects::default();
    tile.answer(
        drawings::Asked::DrawingsAll,
        answered(json!({"drawings": []})),
        &mut fx,
    );
    assert!(!tile.drawn_waiting && !tile.drawn_again);
    assert!(
        matches!(fx.recorded(), [Effect::Then(Then::ReadDrawn)]),
        "{:?}",
        fx.recorded()
    );
    let mut fx = Effects::default();
    tile.answer(
        drawings::Asked::DrawingList("p".to_owned()),
        answered(json!({"drawings": []})),
        &mut fx,
    );
    assert!(!tile.list_waiting && !tile.list_again);
    assert!(
        matches!(
            fx.recorded().last(),
            Some(Effect::Then(Then::ReadDrawingList))
        ),
        "{:?}",
        fx.recorded()
    );
}

/// A part's holes wanted at a newer revision while an ask was on its way
/// are asked once it comes, not alongside it (#849).
#[test]
fn holes_wanted_again_ask_once_the_answer_comes() {
    let mut model = Model::default();
    model.holes_asked.insert("p".to_owned(), "r1".to_owned());
    model.holes_again.insert("p".to_owned());
    let mut fx = Effects::default();
    model.answer(
        model::Asked::Holes("p".to_owned(), "r1".to_owned()),
        answered(json!({"holes": []})),
        Some(None),
        &mut fx,
    );
    assert!(model.holes_asked.is_empty() && model.holes_again.is_empty());
    assert!(
        matches!(fx.recorded().last(), Some(Effect::Then(Then::FetchHoles(p))) if p == "p"),
        "{:?}",
        fx.recorded()
    );
}

/// One rebuild of the project answers each part it was asked for as its
/// own rebuild would, and asks again a part wanted meanwhile (#849).
#[test]
fn one_rebuild_answers_each_part_asked() {
    let mut model = Model::default();
    for p in ["a", "b"] {
        model.loading.insert(p.to_owned());
    }
    model.again.insert("b".to_owned());
    let mut fx = Effects::default();
    model.answer(
        model::Asked::Rebuilds(vec!["a".to_owned(), "b".to_owned()], None),
        answered(json!({"parts": [{"part": "a"}, {"part": "b"}, {"part": "c"}]})),
        Some(None),
        &mut fx,
    );
    assert!(model.loading.is_empty() && model.again.is_empty());
    let changed: Vec<&str> = (fx.recorded().iter())
        .filter_map(|e| match e {
            Effect::Then(Then::PartChanged(r)) => r["part"].as_str(),
            _ => None,
        })
        .collect();
    assert_eq!(changed, ["a", "b"]);
    assert!(
        matches!(fx.recorded().last(), Some(Effect::Then(Then::AskPart(p))) if p == "b"),
        "{:?}",
        fx.recorded()
    );
}

/// A part list names a part loaded at the revision it lists: it isn't
/// asked for again; one whose revision moved is (#849: each part list a
/// burst read asked every part).
#[test]
fn a_part_list_asks_only_parts_that_moved() {
    let mut model = Model::default();
    model.apply_part(&json!({"part": "p", "revision": "r1", "features": []}));
    model.apply_part(&json!({"part": "q", "revision": "r1", "features": []}));
    let mut fx = Effects::default();
    model.answer(
        model::Asked::Parts,
        answered(json!({"parts": [{"part": "p", "revision": "r1"},
                                  {"part": "q", "revision": "r2"}]})),
        None,
        &mut fx,
    );
    let asked: Vec<&str> = (fx.recorded().iter())
        .filter_map(|e| match e {
            Effect::Then(Then::AskPart(p)) => Some(p.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(asked, ["q"]);
}

/// #1021: a part read at a revision that lacks it (an added part, shown
/// swapped to HEAD) is a part with nothing in it there, not a broken one;
/// a failure with more to say than that stays one.
#[test]
fn a_part_a_revision_lacks_is_empty_there_not_broken() {
    let absent = Error::new(Code::NotFound, "no part de")
        .with("part", "de")
        .with("commit", "05d76f43");
    assert_eq!(model::absent_at(&absent), Some("de"));
    let feature = absent.clone().with("feature", "b");
    assert_eq!(model::absent_at(&feature), None);
    let working = Error::new(Code::NotFound, "no part de").with("part", "de");
    assert_eq!(model::absent_at(&working), None);
    let report = |rev: Option<&str>, e: &Error| {
        let mut model = Model::default();
        model.loading.insert("de".to_owned());
        let mut fx = Effects::default();
        let rev = rev.map(str::to_owned);
        model.answer(
            model::Asked::Rebuild("de".to_owned(), rev.clone()),
            Err(e.clone()),
            Some(rev),
            &mut fx,
        );
        match fx.recorded() {
            [Effect::Then(Then::PartChanged(r))] => r.clone(),
            other => panic!("{other:?}"),
        }
    };
    let r = report(Some("HEAD"), &absent);
    assert!(r.get("error").is_none(), "{r}");
    assert_eq!(r["features"], json!([]));
    // In the working files, a part that isn't there is still a failure.
    assert!(report(None, &working).get("error").is_some());
}

/// #1661: a batch of meshes the daemon refuses (one occurrence it can't
/// find) is asked again a body at a time, so the rest still come; a
/// body asked for alone that fails is the failure.
#[test]
fn a_failed_batch_of_meshes_is_asked_again_a_body_at_a_time() {
    let gone = || {
        Err(Error::new(
            Code::NotFound,
            "no occurrence c1/brkt/b in assembly d",
        ))
    };
    let key = |s: &str| ("d".to_owned(), s.to_owned());
    let asked = vec![
        (key("c1/brkt/b/blade"), "h1".to_owned()),
        (key("c2/blk"), "h2".to_owned()),
    ];
    let mut model = Model::default();
    let mut fx = Effects::default();
    model.answer(
        model::Asked::Meshes(asked.clone()),
        gone(),
        Some(None),
        &mut fx,
    );
    assert!(
        matches!(fx.recorded(), [Effect::Then(Then::FetchAlone(a))] if *a == asked),
        "{:?}",
        fx.recorded()
    );
    let mut fx = Effects::default();
    let (k, h) = asked[0].clone();
    model.answer(model::Asked::Mesh(k, h), gone(), Some(None), &mut fx);
    assert!(
        matches!(fx.recorded(), [Effect::Fail(e)] if e.code == Code::NotFound),
        "{:?}",
        fx.recorded()
    );
}

/// #2574: a batch of meshes that was cancelled is said to be, once, and
/// none of its bodies is asked for again.
#[test]
fn a_cancelled_batch_of_meshes_isnt_asked_for_again() {
    let report = |revision: &str, c: &str| {
        let solid = |s: &str, h: &str| json!({"solid": s, "features": [], "ok": true, "hash": h});
        json!({"part": "p", "revision": revision, "features": [],
               "solids": [solid("a", "ha"), solid("b", "hb"), solid("c", c)]})
    };
    let mut model = Model::default();
    let wanted = model.apply_part(&report("r1", "hc"));
    let asked = model.ask(wanted);
    assert_eq!(asked.len(), 3);
    let mut fx = Effects::default();
    model.answer(
        model::Asked::Meshes(asked),
        Err(Error::new(Code::Cancelled, "cancelled")),
        Some(None),
        &mut fx,
    );
    assert!(
        matches!(fx.recorded(), [Effect::Then(Then::MeshesCancelled(p, e))]
            if p == "p" && e.code == Code::Cancelled),
        "{:?}",
        fx.recorded()
    );
    assert!(model.mesh_retries.is_empty());
    // Nor by a later report, the same or an edit's: only what it changed.
    let wanted = model.apply_part(&report("r1", "hc"));
    assert!(model.ask(wanted).is_empty());
    let wanted = model.apply_part(&report("r2", "hd"));
    let c = (("p".to_owned(), "c".to_owned()), "hd".to_owned());
    assert_eq!(model.ask(wanted), [c]);
    assert_eq!(model.left_out.len(), 2, "c's old body is gone");
}

/// #2574: one mesh serves every part that shows a body, so a cancel for
/// one leaves it out of them all, and a mesh for one is there for all.
#[test]
fn a_cancelled_body_two_parts_show_is_left_out_of_both() {
    let report = |part: &str, revision: &str, solid: &str| {
        json!({"part": part, "revision": revision, "features": [], "solids":
            [{"solid": solid, "features": [], "ok": true, "hash": "h"}]})
    };
    let cancelled = |model: &mut Model, asked| {
        let mut fx = Effects::default();
        let e = Error::new(Code::Cancelled, "cancelled");
        model.answer(model::Asked::Meshes(asked), Err(e), Some(None), &mut fx);
    };
    let mut model = Model::default();
    let wanted = model.apply_part(&report("p", "r1", "b"));
    let asked = model.ask(wanted);
    let wanted = model.apply_part(&report("root", "r1", "c1"));
    assert!(model.ask(wanted).is_empty(), "p's request brings it");
    cancelled(&mut model, asked);
    // An edit elsewhere has the other part report again.
    let wanted = model.apply_part(&report("root", "r2", "c1"));
    assert!(!wanted.is_empty() && model.ask(wanted).is_empty());

    // A part opened later loads it, and then nobody lacks it.
    let mut model = Model::default();
    let wanted = model.apply_part(&report("root", "r1", "c1"));
    let asked = model.ask(wanted);
    cancelled(&mut model, asked);
    assert!(model.leaves_out("root"));
    let wanted = model.apply_part(&report("p", "r1", "b"));
    assert_eq!(model.ask(wanted).len(), 1);
    let mesh = ryucad::mesh::WireBody {
        feature: "b".into(),
        hash: "h".into(),
        mesh: Err(json!({})),
    };
    assert!(model.take_mesh("p", mesh));
    assert!(model.lacking("root").is_empty() && !model.leaves_out("root"));
}

/// #2281: a mesh whose request failed in a way that may pass is asked for
/// again after a while, a few times, and only then said to have failed.
#[test]
fn a_mesh_that_failed_in_passing_is_asked_again_then_said() {
    use crate::core::model::MESH_RETRIES;
    let key = ("p".to_owned(), "b".to_owned());
    let mut model = Model::default();
    let fail = |model: &mut Model| {
        let mut fx = Effects::default();
        model.answer(
            model::Asked::Mesh(key.clone(), "h".to_owned()),
            Err(Error::new(Code::Daemon, "answered badly")),
            None,
            &mut fx,
        );
        fx.recorded().len()
    };
    for after in MESH_RETRIES {
        let before = Instant::now();
        assert_eq!(fail(&mut model), 0);
        // Not before it is due, and once when it is.
        assert!(model.take_mesh_retries(before).is_empty());
        let due = model.mesh_retry_at().expect("a retry");
        assert!(due >= before + after);
        assert_eq!(model.take_mesh_retries(due), std::slice::from_ref(&key));
        assert!(model.take_mesh_retries(due).is_empty());
        assert_eq!(model.mesh_retry_at(), None);
    }
    assert_eq!(fail(&mut model), 1);
    assert_eq!(model.mesh_retry_at(), None);
}

/// Bodies an answer brings without a mesh are said to have failed, once
/// for them all: they would only be missing from the view (#2281).
#[test]
fn bodies_without_a_mesh_are_said_once() {
    let failed = || Err(Error::new(Code::MeshFailed, "can't mesh the body"));
    let bytes = ryucad::mesh::encode_compact(&[("a", failed()), ("b", failed())]);
    let asked = ["a", "b"].map(|s| (("p".to_owned(), s.to_owned()), "h".to_owned()));
    let mut fx = Effects::default();
    Model::default().answer(
        model::Asked::Meshes(asked.to_vec()),
        Ok(Answer {
            result: json!({}),
            binary: Some(bytes),
            raw: None,
        }),
        None,
        &mut fx,
    );
    assert!(
        matches!(fx.recorded(), [Effect::Fail(e)] if e.code == Code::MeshFailed
            && e.message == "can't mesh the body (and 1 more in p)"),
        "{:?}",
        fx.recorded()
    );
}

/// After a lost daemon the part list has a loaded part at the listed
/// revision ask for what it lacks, once (#2281).
#[test]
fn a_part_list_after_a_loss_asks_for_what_was_lost() {
    let mut model = Model::default();
    model.apply_part(&json!({"part": "p", "revision": "r1", "features": [],
        "solids": [{"solid": "b", "features": [], "ok": true, "hash": "h"}]}));
    let list = |model: &mut Model| {
        let mut fx = Effects::default();
        let parts = json!({"parts": [{"part": "p", "revision": "r1"}], "model": ["p"]});
        model.answer(model::Asked::Parts, answered(parts), None, &mut fx);
        fx.recorded()
            .iter()
            .filter(|e| matches!(e, Effect::Then(Then::FetchLacking(p)) if p == "p"))
            .count()
    };
    assert_eq!(list(&mut model), 0);
    model.on_lost();
    assert_eq!(model.lacking("p"), [("p".to_owned(), "b".to_owned())]);
    assert_eq!(list(&mut model), 1);
    assert_eq!(list(&mut model), 0);
}

#[test]
fn a_forms_faces_are_kept_by_place() {
    let key = ("p".to_owned(), "d".to_owned());
    let face = |n: &str, at: Option<&str>| match at {
        Some(a) => json!({"name": n, "origin": {"feature": "d", "part": "form", "form_at": a}}),
        None => json!({"name": n, "origin": {"feature": "plate"}}),
    };
    let v = json!({"bodies": [{"solid": "plate", "edges": [], "faces": [
        face("a1", Some("p1")), face("a2", Some("p1")), face("b1", Some("p5")),
        face("x", None)]}]});
    let m = Made::from_inspect(&key, "r1", &v);
    assert_eq!(m.place_faces("p1"), ["p/plate/a1", "p/plate/a2"]);
    assert_eq!(m.place_faces("p5"), ["p/plate/b1"]);
    assert!(m.place_faces("p9").is_empty());
    // Every face of the form is still what choosing it paints.
    assert_eq!(m.faces[&("p".to_owned(), "plate".to_owned())].len(), 3);
}

/// Few bodies go 4 to a request; many go in at most 256 requests, each of
/// which costs the daemon something of its own.
#[test]
fn how_many_bodies_go_to_a_mesh_request_and_on_how_many_connections() {
    for (n, each) in [(1, 4), (800, 4), (1_024, 4), (4_000, 16), (10_000, 40)] {
        assert_eq!(mesh_batch(n), each);
    }
    assert_eq!(
        [0, 1, 10, 32, 40, 256].map(mesh_connections),
        [1, 1, 10, 32, 32, 32]
    );
}

#[test]
fn a_blends_faces_are_kept_by_edge_and_a_holes_by_point() {
    let (a, b) = ("a".repeat(32), "b".repeat(32));
    let v = json!({"bodies": [{"solid": "base", "edges": [], "faces": [
        {"name": "r1", "origin": {"feature": "round", "replaces": [a]}},
        {"name": "r2", "origin": {"feature": "round", "replaces": [b]}},
        {"name": "t", "origin": {"feature": "base"}}]}]});
    let m = Made::from_inspect(&("p".into(), "round".into()), "r", &v);
    assert_eq!(m.place_faces(&a), ["p/base/r1"]);
    assert_eq!(m.place_faces(&b), ["p/base/r2"]);
    let v = json!({"bodies": [{"solid": "base", "edges": [], "faces": [
        {"name": "w1", "origin": {"feature": "h", "segment": "wall", "point": "p1"}},
        {"name": "w2", "origin": {"feature": "h", "segment": "wall", "point": "p2"}}]}]});
    let m = Made::from_inspect(&("p".into(), "h".into()), "r", &v);
    assert_eq!(m.place_faces("p2"), ["p/base/w2"]);
}

/// #2403: what the strip asks for never goes ahead of what the window
/// draws. The part list answered last leaves nothing waited for, but the
/// report of the one assembly it shows is then to be asked for, and first.
#[test]
fn who_uses_what_is_asked_after_the_first_report() {
    let (link, jobs, _aside) = Link::detached("me");
    let daemon = Daemon {
        exe: PathBuf::new(),
        version: <ryucad::Cad as ryu_session::Serve>::version(),
    };
    let wake: Wake = Arc::new(|| {});
    let mut ws = Workspace::with_link(Path::new("."), &daemon, "me", wake, link);
    let sent = || jobs.try_iter().map(|(t, r, _)| (t, r)).collect::<Vec<_>>();
    let said = |ws: &mut Workspace, ticket: u64, answer: Result<Answer>| {
        ws.handle(Event::Answer { ticket, answer });
    };
    // More parts than are loaded whole, so only the root is asked for.
    let parts: Vec<Value> = (0..=LOAD_WHOLE)
        .map(|k| json!({"part": format!("p{k}"), "revision": "r"}))
        .chain([json!({"part": "root", "kind": "assembly", "revision": "r"})])
        .collect();
    let mut list = None;
    for _ in 0..5 {
        for (ticket, req) in sent() {
            match req {
                Request::PartList {} => list = Some(ticket),
                _ => said(&mut ws, ticket, Err(Error::new(Code::Usage, "no"))),
            }
        }
        ws.pending.retain(|t, _| Some(*t) == list);
        ws.flush_stale();
    }
    assert_eq!(ws.pending.len(), 1, "{}", ws.waiting_on());
    let answer = answered(json!({"parts": parts, "model": ["root"]}));
    said(&mut ws, list.expect("the list is asked for"), answer);
    ws.flush_stale();
    let asked: Vec<String> = sent().iter().map(|(_, r)| r.method()).collect();
    assert_eq!(asked, ["rebuild"], "the report, and nothing before it");
    // Once it is in, and nothing is waited for, who uses what is.
    let rebuild = *ws.pending.keys().next().unwrap();
    let report = json!({"part": "root", "kind": "assembly", "revision": "r", "features": []});
    said(&mut ws, rebuild, answered(json!({"parts": [report]})));
    for _ in 0..5 {
        ws.flush_stale();
        for (ticket, req) in sent() {
            if req.method() == "part.uses" {
                return;
            }
            said(&mut ws, ticket, Err(Error::new(Code::Usage, "no")));
        }
    }
    panic!("part.uses was never asked for: {}", ws.waiting_on());
}

/// #2403: `part.uses` is asked after every change that may move it; an
/// answer that says what was known draws nothing again, and one that
/// doesn't, does.
#[test]
fn the_same_uses_again_draw_nothing_again() {
    let (link, _jobs, _aside) = Link::detached("me");
    let none = Daemon {
        exe: PathBuf::new(),
        version: <ryucad::Cad as ryu_session::Serve>::version(),
    };
    let mut ws = Workspace::with_link(Path::new("."), &none, "me", Arc::new(|| {}), link);
    for (id, kind) in [("rig", "assembly"), ("pin", "part")] {
        let listed = Listed::from_json(&json!({"part": id, "kind": kind, "revision": "r"}));
        ws.model.listed.insert(id.to_owned(), listed);
    }
    let mut told = |uses: Value| {
        let answer = Answer {
            result: json!({"uses": uses}),
            binary: None,
            raw: None,
        };
        let before = ws.model.generation;
        ws.answered(Route::Model(model::Asked::Uses), Ok(answer));
        ws.flush_stale();
        ws.model.generation != before
    };
    assert!(told(json!({"rig": {"pin": 1}})));
    assert!(!told(json!({"rig": {"pin": 1}})), "the same again");
    assert!(told(json!({"rig": {}})));
}

/// #2799: a window that only waits asks again for a mesh that failed in
/// passing, as one that ticks does.
#[test]
fn a_wait_asks_again_for_a_mesh_that_failed_in_passing() {
    let (mut link, jobs, _aside) = Link::detached("me");
    let say = link.hears();
    // A daemon that fails the mesh in passing, then for good, and
    // refuses everything else.
    let daemon = std::thread::spawn(move || {
        let mut meshes = 0;
        for (ticket, req, _) in jobs {
            let code = match req {
                Request::MeshGet { .. } => {
                    meshes += 1;
                    [Code::Daemon, Code::MeshFailed][(meshes - 1).min(1)]
                }
                _ => Code::Usage,
            };
            let answer = Err(Error::new(code, "no"));
            if say.send(Event::Answer { ticket, answer }).is_err() {
                break;
            }
        }
        meshes
    });
    let none = Daemon {
        exe: PathBuf::new(),
        version: <ryucad::Cad as ryu_session::Serve>::version(),
    };
    let wake: Wake = Arc::new(|| {});
    let mut ws = Workspace::with_link(Path::new("."), &none, "me", wake, link);
    let wanted = ws.model.apply_part(
        &json!({"part": "p", "revision": "r", "features": [], "solids":
            [{"solid": "b", "features": [], "ok": true, "hash": "h"}]}),
    );
    assert_eq!(wanted.len(), 1);
    ws.fetch(wanted);
    let refused = |ws: &Workspace| ws.errors.iter().any(|e| e.code == Code::MeshFailed);
    let asked_again = ws.wait_until(Duration::from_secs(20), refused);
    assert!(asked_again, "{}", ws.waiting_on());
    drop(ws);
    assert_eq!(daemon.join().unwrap(), 2);
}

/// #2818: a wait begun after the daemon was lost gives up at once, as one
/// it is lost in does: nothing more would come.
#[test]
fn a_wait_begun_after_the_daemon_is_lost_gives_up() {
    let (mut link, _jobs, _aside) = Link::detached("me");
    let say = link.hears();
    let none = Daemon {
        exe: PathBuf::new(),
        version: <ryucad::Cad as ryu_session::Serve>::version(),
    };
    let wake: Wake = Arc::new(|| {});
    let mut ws = Workspace::with_link(Path::new("."), &none, "me", wake, link);
    let limit = Duration::from_secs(20);
    say.send(Event::Lost).unwrap();
    assert!(
        ws.wait_until(limit, |ws| ws.lost),
        "what it waited for came"
    );
    let start = Instant::now();
    assert!(!ws.wait_until(limit, |_| false));
    assert!(start.elapsed() < limit / 2, "{:?}", start.elapsed());
    drop(say);
}
