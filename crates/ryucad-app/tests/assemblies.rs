//! Assemblies in the window against a real daemon: an assembly's
//! occurrences drawn where its instances put them, the project's one root
//! assembly shown by default, and a focus an agent sets followed.

mod common;

use common::{Project, mated, ryucad};
use ryucad::live::SelectMode;
use ryucad_app::core::workspace::Workspace;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(30);

/// A bolt and an assembly placing it twice.
fn assembled() -> Project {
    let p = Project::new();
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b1", "--of", "bolt",
    ]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b2", "--of", "bolt", "--origin", "40,0,0",
    ]);
    p
}

fn key(part: &str, f: &str) -> (String, String) {
    (part.to_owned(), f.to_owned())
}

#[test]
fn the_window_draws_an_assembly_where_it_places_its_parts() {
    let p = assembled();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && ws.model.meshes.contains_key(&key("frame", "b1/shank"))
            && ws.model.meshes.contains_key(&key("frame", "b2/shank"))
    }));
    let frame = ws.part("frame").unwrap();
    assert!(frame.assembly);
    assert_eq!(frame.features[1].instance.as_ref().unwrap().part, "bolt");
    // One mesh for both bolts, fetched once; the second drawn 40 mm along
    // x from the first.
    assert!(Arc::ptr_eq(
        &ws.model.meshes[&key("frame", "b1/shank")],
        &ws.model.meshes[&key("frame", "b2/shank")]
    ));
    let at = |k: &str| ws.model.pose(&key("frame", k)).origin;
    let (a, b) = (at("b1/shank"), at("b2/shank"));
    assert!((b[0] - a[0] - 0.04).abs() < 1e-9, "{a:?} {b:?}");
    let fetched = ws.model.fetched;
    // The frame is the one root: it is what the window draws.
    assert_eq!(ws.model.shown(), ["frame"]);
    let drawn: Vec<_> = ws.model.drawn().map(|(k, ..)| k.clone()).collect();
    assert_eq!(drawn, [key("frame", "b1/shank"), key("frame", "b2/shank")]);
    // An agent shows the human the bolt alone.
    p.ok(&["focus", "bolt"]);
    assert!(ws.wait_until(WAIT, |ws| ws.model.focus.as_deref() == Some("bolt")));
    assert!(ws.wait_until(WAIT, |ws| {
        ws.model.meshes.contains_key(&key("bolt", "shank"))
    }));
    let drawn: Vec<_> = ws.model.drawn().map(|(k, ..)| k.clone()).collect();
    assert_eq!(drawn, [key("bolt", "shank")]);
    assert_eq!(
        ws.model.fetched, fetched,
        "the bolt's own mesh is the same body's"
    );
    // A move fetches nothing: the bolt is drawn where it is now.
    ws.set_focus(None);
    p.ok(&["assembly", "move", "frame", "b2", "--translate", "0,10,0"]);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && ws.model.focus.is_none()
            && (ws.model.pose(&key("frame", "b2/shank")).origin[1] - 0.01).abs() < 1e-9
    }));
    assert_eq!(ws.model.fetched, fetched);
}

#[test]
fn the_form_edits_an_instance() {
    let p = assembled();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.part("frame").is_some()));
    ws.open_form(Some(key("frame", "b2")));
    assert!(ws.wait_until(WAIT, |ws| ws.forms.form.is_some()));
    let f = ws.forms.form.as_mut().unwrap();
    assert_eq!(f.ty, "instance");
    assert_eq!(f.origin[0].read, "40 mm");
    assert_eq!(f.rev.as_ref().unwrap().read, "working");
    f.origin[1].text = "15 mm".into();
    f.fixed.as_mut().unwrap().chosen = true;
    ws.save_form();
    assert!(ws.wait_until(WAIT, |ws| {
        ws.forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    }));
    let shown = p.ok(&["feature", "show", "frame", "b2"]);
    assert_eq!(
        shown["pose"]["origin_m"],
        serde_json::json!([0.04, 0.015, 0])
    );
    assert_eq!(shown["fixed"], true);
    // The tree says so.
    assert!(ws.wait_until(WAIT, |ws| {
        ws.part("frame")
            .and_then(|p| p.feature("b2"))
            .and_then(|f| f.instance.as_ref())
            .is_some_and(|i| i.fixed)
    }));
}

#[test]
fn the_tree_says_what_mates_leave_and_a_mate_paints_its_faces() {
    let p = mated();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && ws
                .part("frame")
                .is_some_and(|f| f.feature("ring").is_some())
    }));
    let frame = ws.part("frame").unwrap();
    let solve = frame.solve.as_ref().unwrap();
    assert!(solve.converged && !solve.stale, "{solve:?}");
    let pin = frame.feature("pin").unwrap().instance.as_ref().unwrap();
    assert_eq!(pin.solve, Some(("under".to_owned(), 1)));
    let m = frame.feature("m1").unwrap().mate.as_ref().unwrap();
    assert_eq!(
        (m.form.as_str(), m.state.as_deref()),
        ("revolute", Some("well"))
    );
    assert_eq!(
        frame.feature("ring").unwrap().copies,
        ["ring:1/pin", "ring:2/pin", "ring:3/pin"]
    );
    // The copies are drawn, under the pattern.
    assert!(ws.wait_until(WAIT, |ws| {
        ws.model
            .meshes
            .contains_key(&key("frame", "ring:2/pin/shank"))
    }));
    // Chosen, the mate paints the faces its connectors are on.
    ws.choose(Some(key("frame", "m1")));
    let made = ws.model.made.as_ref().expect("the mate's faces");
    let bodies: Vec<&String> = made.faces.keys().map(|(_, b)| b).collect();
    assert_eq!(bodies, ["base/slab", "pin/shank"]);
}

#[test]
fn the_window_finds_which_instances_interfere_and_goes_stale_on_edits() {
    let p = assembled();
    // A third bolt 4 mm from the first: their shanks, 3 mm in radius,
    // overlap.
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b3", "--of", "bolt", "--origin", "4,0,0",
    ]);
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.model.meshes.contains_key(&key("frame", "b3/shank"))));
    assert_eq!(ws.shown_assembly().as_deref(), Some("frame"));
    ws.check_interference();
    let loaded =
        |ws: &Workspace| ws.idle() && ws.assembly.interference.as_ref().is_some_and(|i| i.loaded);
    assert!(ws.wait_until(WAIT, loaded));
    let i = ws.assembly.interference.as_ref().unwrap();
    assert_eq!(i.pairs.len(), 1, "{i:?}");
    assert_eq!(
        (i.pairs[0].a.as_str(), i.pairs[0].b.as_str()),
        ("frame/b1/shank", "frame/b3/shank")
    );
    assert!(i.faces().all(|f| f.starts_with("frame/b")));
    // Moved clear, the list goes stale and paints nothing. It isn't asked
    // again on its own (design 525): the old answer stays listed.
    p.ok(&["assembly", "move", "frame", "b3", "--translate", "20mm,0,0"]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.assembly.interference.as_ref().is_some_and(|i| i.stale)));
    let i = ws.assembly.interference.as_ref().unwrap();
    assert!(i.loaded, "{i:?}");
    assert_eq!(i.pairs.len(), 1, "{i:?}");
    assert_eq!(i.faces().count(), 0, "{i:?}");
    // Check again asks anew, and finds it clear.
    ws.check_interference();
    assert!(ws.wait_until(WAIT, |ws| {
        loaded(ws)
            && ws
                .assembly
                .interference
                .as_ref()
                .is_some_and(|i| !i.stale && i.pairs.is_empty())
    }));
}

#[test]
fn the_window_hides_as_its_own_request_answers() {
    let p = assembled();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.part("frame").is_some()));
    // #143: with the notification lost, the answer alone hides it.
    ws.deaf = true;
    ws.set_visibility(vec!["frame/b2".into()], Vec::new(), Vec::new(), false);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    let hidden: Vec<String> = ws.model.hidden.iter().cloned().collect();
    assert_eq!(hidden, ["frame/b2"]);
}

/// [`common::two_bolts`] (b1 fixed, b2 40 mm along x) with motions `lift`
/// (b2 up 30 mm in 4 steps) and `slam` (b2 40 mm along -x, into b1, in 11
/// steps).
fn with_motions() -> Project {
    let p = common::two_bolts();
    p.ok(&[
        "motion",
        "save",
        "frame",
        "lift",
        "--steps",
        "4",
        "--drives",
        r#"[{"instances": ["b2"], "translate": {"direction": "z", "from": "0 mm", "to": "30 mm"}}]"#,
    ]);
    p.ok(&[
        "motion",
        "save",
        "frame",
        "slam",
        "--steps",
        "11",
        "--drives",
        r#"[{"instances": ["b2"], "translate": {"direction": [-1, 0, 0], "from": "0 mm", "to": "40 mm"}}]"#,
    ]);
    p
}

fn shown_of(p: &Project) -> serde_json::Value {
    p.ok(&["participants"])["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "human")
        .map(|x| x["motion"].clone())
        .unwrap()
}

/// The window as the session tells of it now, to hand over later as a
/// notification that comes late.
fn told(p: &Project) -> serde_json::Value {
    let all = p.ok(&["participants"]);
    let me = (all["participants"].as_array().unwrap().iter())
        .find(|x| x["kind"] == "human")
        .expect("the window");
    serde_json::json!({ "participant": me })
}

/// #2666: a window's answers and its notifications come on two
/// connections, so one of a change before its last may come after that
/// one's answer. Each setting the window follows is changed, answered, and
/// then the participant as it was before is heard: nothing goes back.
#[test]
fn a_late_notification_undoes_nothing_the_window_did_since() {
    let p = with_motions();
    let steps = r#"[{"instances": ["b2"], "translate": [0, 0, 10]}]"#;
    p.ok(&["explode", "save", "frame", "apart", "--steps", steps]);
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let b2 = key("frame", "b2/shank");
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.model.meshes.contains_key(&b2)));
    // The assembly shown is the one its explodes and motions are of.
    ws.set_focus(Some("frame".into()));
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.assembly.explodes.part.is_some()
        && ws.assembly.motions.part.is_some()));
    let agent = p.ok(&["participants"])["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "agent")
        .map(|x| x["id"].as_str().unwrap().to_owned())
        .expect("the CLI's agent");
    ws.show_motion(Some("lift"), Some(0.25), Some(false), false);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.assembly.motions.shown.is_some()
        && ws.assembly.motions.frames.is_some()));

    type Do = Box<dyn Fn(&mut Workspace)>;
    type Is = Box<dyn Fn(&Workspace) -> bool>;
    let whom = agent.clone();
    let cases: Vec<(&str, Do, Is)> = vec![
        (
            "Play",
            Box::new(|ws| ws.play_motion(true)),
            Box::new(|ws| ws.assembly.motions.playing()),
        ),
        (
            "Pause",
            Box::new(|ws| ws.play_motion(false)),
            Box::new(|ws| {
                (ws.assembly.motions.shown.as_ref()).is_some_and(|m| !m.playing)
                    && !ws.assembly.motions.playing()
            }),
        ),
        (
            "an explode",
            Box::new(|ws| ws.show_explode(Some("apart"), Some(1.0), false)),
            Box::new(|ws| {
                ws.assembly.explodes.shown.is_some() && ws.assembly.motions.shown.is_none()
            }),
        ),
        (
            "a section",
            Box::new(|ws| ws.add_section("xy")),
            Box::new(|ws| ws.view.sections.planes.len() == 1),
        ),
        (
            "a hide",
            Box::new(|ws| {
                let b1 = vec!["frame/b1".to_owned()];
                ws.set_visibility(b1, Vec::new(), Vec::new(), false);
            }),
            Box::new(|ws| ws.model.hidden.contains("frame/b1")),
        ),
        (
            "X-ray",
            Box::new(|ws| ws.set_xray(true)),
            Box::new(|ws| ws.model.xray),
        ),
        (
            "a part made see-through",
            Box::new(|ws| ws.set_see_through("frame/b2", false)),
            Box::new(|ws| ws.model.see_through.contains("frame/b2")),
        ),
        (
            "following",
            Box::new(move |ws| ws.follow(Some(agent.clone()))),
            Box::new(move |ws| ws.session.following.as_deref() == Some(whom.as_str())),
        ),
    ];
    let mut undone = Vec::new();
    for (what, change, is) in cases {
        let before = told(&p);
        change(&mut ws);
        assert!(ws.wait_until(WAIT, |ws| ws.idle() && is(ws)), "{what}");
        let started = ws.assembly.motions.started;
        ws.hear("participant.changed", &before);
        if !is(&ws) || ws.assembly.motions.started != started {
            undone.push(what);
        }
        // What comes after it is heard as ever.
        ws.hear("participant.changed", &told(&p));
        assert!(is(&ws), "{what}");
    }
    assert!(undone.is_empty(), "a late notification undid {undone:?}");
    // And so is an agent's change to the window.
    p.ok(&["xray", "off"]);
    assert!(ws.wait_until(WAIT, |ws| !ws.model.xray));
}

/// #2667: a click, a section plane, a slider let go and Play show before
/// the session answers. A notification of the window as it was, heard before the answer, doesn't
/// put them back; what the session says after its answer is heard, and a
/// refused click goes.
#[test]
fn a_notification_before_the_answer_undoes_nothing_shown() {
    let p = with_motions();
    let steps = r#"[{"instances": ["b2"], "translate": [0, 0, 10]}]"#;
    p.ok(&["explode", "save", "frame", "apart", "--steps", steps]);
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    ws.set_focus(Some("frame".into()));
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.assembly.explodes.part.is_some()
        && ws.assembly.motions.part.is_some()));
    let selected = |ws: &Workspace| ws.myself().unwrap().selection.clone();
    let (b1, b2) = ("frame/b1".to_owned(), "frame/b2".to_owned());
    let heard = |ws: &mut Workspace, told: &serde_json::Value| {
        assert!(!ws.idle(), "answered already");
        ws.hear("participant.changed", told);
    };

    ws.select(vec![b1.clone()], SelectMode::Replace);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    let before = told(&p);
    assert_eq!(before["participant"]["selection"], serde_json::json!([b1]));
    // Two clicks, neither answered: nothing pumps the window's link here.
    ws.select(vec![b2.clone()], SelectMode::Add);
    heard(&mut ws, &before);
    assert_eq!(selected(&ws), [b1.clone(), b2.clone()]);
    ws.select(vec![b1.clone()], SelectMode::Remove);
    heard(&mut ws, &before);
    assert_eq!(selected(&ws), [b2.as_str()]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert_eq!(selected(&ws), [b2.as_str()]);
    // One the session refuses goes, back to what it has.
    ws.select(vec!["frame/none".into()], SelectMode::Replace);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert_eq!(selected(&ws), [b2.as_str()]);

    let before = told(&p);
    let plane = ryucad::section::Plane::new([0.0; 3], [0.0, 0.0, 1.0]).unwrap();
    ws.set_sections(vec![plane]);
    heard(&mut ws, &before);
    assert_eq!(ws.view.sections.planes.len(), 1, "the plane went");
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert_eq!(ws.view.sections.planes.len(), 1);
    // An agent's change to the window comes through as ever.
    p.ok(&["section", "--off"]);
    assert!(ws.wait_until(WAIT, |ws| ws.view.sections.planes.is_empty()));

    // The motion's slider and Play, against the motion shown elsewhere.
    ws.show_motion(Some("lift"), Some(0.75), Some(false), false);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.assembly.motions.shown.is_some()));
    let elsewhere = told(&p);
    ws.show_motion(None, Some(0.25), Some(false), false);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    // As the window last heard it, but where the motion was.
    let mut before = told(&p);
    before["participant"]["motion"] = elsewhere["participant"]["motion"].clone();
    let at = |ws: &Workspace| {
        let m = &ws.assembly.motions;
        m.fraction(std::time::Instant::now()).unwrap()
    };
    ws.jump_motion(0.5);
    heard(&mut ws, &before);
    assert_eq!(at(&ws), 0.5, "the motion's slider went back");
    // Another, let go before the first is answered: the first's answer
    // doesn't take it back either.
    ws.jump_motion(1.0);
    while !ws.idle() {
        ws.wait_until(Duration::from_millis(1), |_| false);
        assert_eq!(at(&ws), 1.0, "the first answer took the slider back");
    }
    ws.play_motion(true);
    let started = ws.assembly.motions.started;
    heard(&mut ws, &before);
    assert!(ws.assembly.motions.playing());
    assert_eq!(ws.assembly.motions.started, started, "Play began again");
    assert!(ws.wait_until(WAIT, |ws| ws.idle()) && ws.assembly.motions.playing());
    ws.play_motion(false);
    heard(&mut ws, &before);
    assert!(!ws.assembly.motions.playing());
    assert!(ws.wait_until(WAIT, |ws| ws.idle()) && !ws.assembly.motions.playing());

    // The explode's slider.
    ws.show_explode(Some("apart"), Some(0.25), false);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.assembly.explodes.shown.is_some()));
    let mut before = told(&p);
    before["participant"]["explode"]["fraction"] = serde_json::json!(0.75);
    ws.slide_explode(0.5);
    ws.show_explode(None, Some(0.5), false);
    heard(&mut ws, &before);
    assert_eq!(
        ws.assembly.explodes.sliding,
        Some(0.5),
        "the explode's slider went back"
    );
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    let shown = ws.assembly.explodes.shown.as_ref().unwrap();
    assert_eq!((shown.fraction, ws.assembly.explodes.sliding), (0.5, None));
    // Refused, it goes back to what the session has.
    ws.slide_explode(1.0);
    ws.show_explode(Some("none"), Some(1.0), false);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert_eq!(ws.assembly.explodes.sliding, None);
    assert_eq!(ws.assembly.explodes.shown.as_ref().unwrap().fraction, 0.5);

    // What the session said after its answer, heard before it, is newer.
    let mut later = told(&p);
    later["participant"]["seq"] = serde_json::json!(1_000_000);
    later["participant"]["selection"] = serde_json::json!([]);
    ws.select(vec![b1.clone()], SelectMode::Replace);
    heard(&mut ws, &later);
    assert_eq!(selected(&ws), [b1]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert!(selected(&ws).is_empty());
}

#[test]
fn the_window_shows_plays_and_follows_a_participants_motion() {
    let p = with_motions();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let b2 = key("frame", "b2/shank");
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.model.meshes.contains_key(&b2)));
    let z = |ws: &Workspace| ws.model.pose(&b2).origin[2];
    let rest = z(&ws);
    // An agent shows it at its end: b2 drawn 30 mm up, once its frames come.
    p.ok(&[
        "motion",
        "show",
        "lift",
        "--part",
        "frame",
        "--fraction",
        "1",
    ]);
    assert!(ws.wait_until(WAIT, |ws| (z(ws) - rest - 0.03).abs() < 1e-9));
    assert_eq!(ws.assembly.motions.list.len(), 2);
    assert_eq!(
        ws.assembly.motions.frames.as_ref().unwrap().frames.len(),
        120
    );
    // The slider moves it at once, to its nearest frame, and is written.
    ws.slide_motion(0.5);
    let want = 0.03 * 60.0 / 119.0;
    assert!((z(&ws) - rest - want).abs() < 1e-9, "{}", z(&ws) - rest);
    ws.show_motion(None, Some(0.5), Some(false), false);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && ws
                .myself()
                .and_then(|m| m.motion.clone())
                .is_some_and(|m| m.fraction == 0.5)
    }));
    // Play moves it on its own, and says so to the session.
    ws.play_motion(true);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert_eq!(shown_of(&p)["playing"], true);
    let before = z(&ws);
    std::thread::sleep(Duration::from_millis(400));
    ws.tick(std::time::Instant::now());
    assert_ne!(z(&ws), before, "Play moved it");
    ws.play_motion(false);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && !ws.assembly.motions.playing()));
    assert_eq!(shown_of(&p)["playing"], false);
    // An agent's fraction is followed.
    p.ok(&["motion", "show", "--fraction", "0"]);
    assert!(ws.wait_until(WAIT, |ws| (z(ws) - rest).abs() < 1e-12));
    // Nothing is drawn moved once it is off.
    p.ok(&[
        "motion",
        "show",
        "lift",
        "--part",
        "frame",
        "--fraction",
        "1",
    ]);
    assert!(ws.wait_until(WAIT, |ws| z(ws) > rest + 0.029));
    p.ok(&["motion", "show", "--off"]);
    assert!(ws.wait_until(WAIT, |ws| z(ws) == rest && ws.model.exploded.is_none()));
    // An explode shown takes the motion away, and the reverse.
    p.ok(&[
        "explode",
        "save",
        "frame",
        "apart",
        "--steps",
        r#"[{"instances": ["b2"], "translate": [0, 0, 10]}]"#,
    ]);
    p.ok(&[
        "motion",
        "show",
        "lift",
        "--part",
        "frame",
        "--fraction",
        "1",
    ]);
    assert!(ws.wait_until(WAIT, |ws| z(ws) > rest + 0.029));
    p.ok(&["explode", "show", "apart"]);
    assert!(ws.wait_until(WAIT, |ws| (z(ws) - rest - 0.01).abs() < 1e-9));
    assert!(ws.assembly.motions.shown.is_none());
    // Edited from the window: the motion's range written.
    p.ok(&["motion", "show", "lift", "--part", "frame"]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.assembly.motions.current("frame").is_some()));
    let entry = ws.assembly.motions.current("frame").unwrap().clone();
    let typed = ws.assembly.motions.edit(&entry);
    typed.ranges[0].to = "50 mm".into();
    typed.steps = "6".into();
    ws.save_motion();
    let file = p.root.join("parts/frame/motions/lift.json");
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && std::fs::read_to_string(&file).unwrap().contains("50 mm")));
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(written["steps"], 6, "{written}");
}

/// Someone else takes a drive away from the motion a person has open.
#[test]
fn saving_a_motion_whose_drive_was_removed_does_not_crash() {
    let p = with_motions();
    let up =
        r#"{"instances": ["b2"], "translate": {"direction": "z", "from": "0 mm", "to": "30 mm"}}"#;
    let fixed =
        r#"{"instances": ["b1"], "translate": {"direction": "z", "from": "0 mm", "to": "10 mm"}}"#;
    let save = |drives: String| {
        let args = ["motion", "save", "frame", "lift", "--steps", "4"];
        p.ok(&[&args[..], &["--drives", &drives]].concat());
    };
    save(format!("[{up}, {fixed}]"));
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    p.ok(&["motion", "show", "lift", "--part", "frame"]);
    let drives = |ws: &Workspace| {
        let e = ws.assembly.motions.current("frame")?;
        Some(e.drives.as_array()?.len())
    };
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && drives(ws) == Some(2)));
    let entry = ws.assembly.motions.current("frame").unwrap().clone();
    ws.assembly.motions.edit(&entry).ranges[1].to = "20 mm".into();
    save(format!("[{up}]"));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && drives(ws) == Some(1)));
    ws.save_motion();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert!(ws.assembly.motions.editing.is_none());
    assert_eq!(drives(&ws), Some(1));
}

#[test]
fn a_sweep_from_the_window_marks_and_lists_what_collides() {
    let p = with_motions();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.part("frame").is_some()));
    p.ok(&["motion", "show", "slam", "--part", "frame"]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.assembly.motions.frames_current()));
    ws.sweep_motion();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.assembly.motions.sweep.as_ref().is_some_and(|w| w.loaded)));
    let w = ws.assembly.motions.sweep.clone().unwrap();
    assert!(w.error.is_none(), "{w:?}");
    assert_eq!(w.pairs.len(), 1, "{w:?}");
    assert_eq!(w.pairs[0].label("frame"), "b1/shank and b2/shank");
    // Shanks of radius 3 mm meet when b2 has moved 34 mm of 40.
    assert!((w.pairs[0].t - 0.85).abs() < 0.01, "{}", w.pairs[0].t);
    assert!(
        w.marks()
            .iter()
            .any(|m| matches!(m, ryucad_app::core::motion::Mark::Contact(_)))
    );
    // At the contact the faces are painted; at the start they aren't.
    ws.jump_motion(1.0);
    assert!(
        !ws.assembly
            .motions
            .collision_faces(std::time::Instant::now())
            .is_empty()
    );
    ws.jump_motion(0.0);
    assert!(
        ws.assembly
            .motions
            .collision_faces(std::time::Instant::now())
            .is_empty()
    );
    // A change to the assembly makes it stale: listed, painted no more.
    p.ok(&["assembly", "move", "frame", "b2", "--translate", "0,10,0"]);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.assembly.motions.sweep.as_ref().is_some_and(|w| w.stale)
    }));
    ws.jump_motion(1.0);
    assert!(
        ws.assembly
            .motions
            .collision_faces(std::time::Instant::now())
            .is_empty()
    );
}

#[test]
fn a_mate_says_its_value_and_its_limits_are_edited_in_the_form() {
    let p = mated();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.part("frame").is_some_and(|f| f.feature("m1").is_some())));
    let m1 = |ws: &Workspace| {
        ws.part("frame")
            .unwrap()
            .feature("m1")
            .unwrap()
            .mate
            .clone()
            .unwrap()
    };
    assert!(
        m1(&ws).value.as_deref().is_some_and(|v| v.ends_with('°')),
        "{:?}",
        m1(&ws)
    );
    assert_eq!(m1(&ws).limits, Default::default());
    ws.open_form(Some(key("frame", "m1")));
    assert!(ws.wait_until(WAIT, |ws| ws.forms.form.is_some()));
    let f = ws.forms.form.as_mut().unwrap().mate.as_mut().unwrap();
    f.limits[0].text = "-10 deg".into();
    f.limits[1].text = "35 deg".into();
    ws.save_form();
    assert!(ws.wait_until(WAIT, |ws| {
        ws.forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    }));
    let shown = p.ok(&["feature", "show", "frame", "m1"]);
    assert_eq!(shown["limits"]["angle"]["min"], "-10 deg", "{shown}");
    assert_eq!(shown["limits"]["angle"]["max"], "35 deg", "{shown}");
    // The report's limits reach the window, for its arcs.
    assert!(ws.wait_until(WAIT, |ws| m1(ws).limits.angle.is_some()));
    let (lo, hi) = m1(&ws).limits.angle.unwrap();
    assert!((lo.unwrap() + 10f64.to_radians()).abs() < 1e-12);
    assert!((hi.unwrap() - 35f64.to_radians()).abs() < 1e-12);
}

/// Issue #1661's case, a level deeper too: a box `a`; `b` inserts `a`;
/// `c` inserts `b`; `e` inserts `c`. Each insert moves its source, so
/// every level's body has a hash of its own. The assembly `d` places `c`
/// twice (two levels of inserts), `e` once (three), `b` once (one) and
/// the box once.
fn nested_inserts() -> Project {
    let p = Project::new();
    p.ok(&["part", "create", "a"]);
    p.ok(&[
        "feature", "add", "a", "box", "--id", "blk", "--param", "x=10", "--param", "y=10",
        "--param", "z=10",
    ]);
    for (part, id, of, z) in [
        ("b", "ia", "a", "5"),
        ("c", "ib", "b", "7"),
        ("e", "ic", "c", "11"),
    ] {
        p.ok(&["part", "create", part]);
        p.ok(&[
            "feature",
            "add",
            part,
            "insert",
            "--id",
            id,
            "--of",
            of,
            "--rev",
            "working",
            "--origin",
            &format!("0,0,{z}"),
        ]);
    }
    p.ok(&["part", "create", "d", "--assembly"]);
    for (id, of, at) in [
        ("c1", "c", "0,0,0"),
        ("c2", "c", "40,0,0"),
        ("e1", "e", "0,80,0"),
        ("b1", "b", "0,120,0"),
        ("a1", "a", "0,40,0"),
    ] {
        p.ok(&[
            "feature", "add", "d", "instance", "--id", id, "--of", of, "--origin", at,
        ]);
    }
    p
}

/// Every nested insert's occurrence the assembly `d` places.
const NESTED: [&str; 5] = [
    "c1/ib/ia/blk",
    "c2/ib/ia/blk",
    "e1/ic/ib/ia/blk",
    "b1/ia/blk",
    "a1/blk",
];

fn all_meshed(ws: &Workspace, keys: &[&str]) -> bool {
    ws.idle()
        && keys
            .iter()
            .all(|k| ws.model.meshes.contains_key(&key("d", k)))
}

#[test]
fn nested_inserts_draw_every_occurrence_where_it_is() {
    let p = nested_inserts();
    // The daemon names an inserted solid by its key, `<insert>/<source
    // key>`, at every level.
    let d = p.ok(&["inspect", "d"]);
    let mut solids: Vec<String> = d["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|o| {
            let path = o["path"].as_str().unwrap().to_owned();
            let of = |p: &&serde_json::Value| (&p["part"], &p["rev"]) == (&o["part"], &o["rev"]);
            let part = d["parts"].as_array().unwrap().iter().find(of).unwrap();
            part["bodies"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |s| format!("{path}/{}", s["solid"].as_str().unwrap()))
        })
        .collect();
    solids.sort();
    let mut want = NESTED.map(str::to_owned).to_vec();
    want.sort();
    assert_eq!(solids, want, "{d}");
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(
        ws.wait_until(WAIT, |ws| all_meshed(ws, &NESTED)),
        "meshes {:?}, errors {:?}",
        ws.model.meshes.keys().collect::<Vec<_>>(),
        ws.errors
    );
    assert!(ws.errors.is_empty(), "{:?}", ws.errors);
    let part = ws.part("d").unwrap();
    for (k, path) in [
        ("c1/ib/ia/blk", "c1"),
        ("e1/ic/ib/ia/blk", "e1"),
        ("b1/ia/blk", "b1"),
        ("a1/blk", "a1"),
    ] {
        assert_eq!(part.occurrence(k).unwrap().0.path, path);
        // Hiding an inserted solid's body hides its occurrence.
        assert_eq!(ws.model.leaf(&key("d", k)), format!("d/{path}"));
    }
    // Each drawn where its instance puts it.
    let at = |k: &str| ws.model.pose(&key("d", k)).origin;
    assert!(
        (at("c2/ib/ia/blk")[0] - 0.04).abs() < 1e-9,
        "{:?}",
        at("c2/ib/ia/blk")
    );
    assert!(
        (at("e1/ic/ib/ia/blk")[1] - 0.08).abs() < 1e-9,
        "{:?}",
        at("e1/ic/ib/ia/blk")
    );
    assert!((at("b1/ia/blk")[1] - 0.12).abs() < 1e-9);
    assert!((at("a1/blk")[1] - 0.04).abs() < 1e-9);
    // Meshes are the source's moved: c's body sits 12 mm up in c, e's
    // 23 mm up in e.
    let low = |k: &str| {
        let m = ws.model.meshes[&key("d", k)].mesh.as_ref().unwrap();
        m.positions
            .iter()
            .map(|q| f64::from(q[2]) + m.origin[2])
            .fold(f64::MAX, f64::min)
    };
    assert!(
        (low("c1/ib/ia/blk") - 0.012).abs() < 1e-6,
        "{}",
        low("c1/ib/ia/blk")
    );
    assert!(
        (low("e1/ic/ib/ia/blk") - 0.023).abs() < 1e-6,
        "{}",
        low("e1/ic/ib/ia/blk")
    );
}

#[test]
fn an_occurrence_the_daemon_cant_find_doesnt_blank_the_others() {
    let p = nested_inserts();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| all_meshed(ws, &NESTED)));
    // The window believes in an occurrence `a9` the daemon doesn't place
    // (as 0.12.1's window made up `c1/brkt/b`): the box's solid renamed.
    let part = ws.model.parts.get_mut("d").unwrap();
    let i = part.by_id.remove("a1/blk").unwrap();
    part.solids[i].id = "a9/blk".into();
    // A body of its own, or the box part's own key would ask for it.
    part.solids[i].hash = Some("0bad".into());
    part.by_id.insert("a9/blk".into(), i);
    // Every mesh fetched again, in one batch with the unknown one.
    p.ok(&["config", "set", "display.quality", "fine"]);
    let rest = &NESTED[..4];
    assert!(
        ws.wait_until(WAIT, |ws| all_meshed(ws, rest) && !ws.errors.is_empty()),
        "meshes {:?}, errors {:?}",
        ws.model.meshes.keys().collect::<Vec<_>>(),
        ws.errors
    );
    // Only the unknown occurrence failed.
    assert_eq!(ws.errors.len(), 1, "{:?}", ws.errors);
    assert_eq!(ws.errors[0].code, ryucad::error::Code::NotFound);
    assert!(ws.errors[0].message.contains("a9"), "{:?}", ws.errors[0]);
    assert!(!ws.model.meshes.contains_key(&key("d", "a9/blk")));
}
