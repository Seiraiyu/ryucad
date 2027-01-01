//! An open project follows what agents do, against a real daemon.

mod common;

use common::{Project, ryucad};
use ryucad::doc::project::write_atomic;
use ryucad_app::core::workspace::{HISTORY_EVERY, Workspace};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(30);

/// The daemon's timings by method (#849), asked until it isn't busy:
/// `daemon status` reads them only when nobody holds or waits for the
/// session's lock.
fn methods(p: &Project) -> serde_json::Value {
    let t = Instant::now();
    loop {
        let v = p.ok(&["daemon", "status", "--timings"]);
        if v["timings"].is_object() {
            return v["timings"]["methods"].clone();
        }
        assert!(t.elapsed() < WAIT, "always busy: {v}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn open(p: &Project) -> Workspace {
    common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap()
}

/// The hash of the mesh the window holds for a feature of part `p`.
fn mesh_hash(ws: &Workspace, feature: &str) -> Option<String> {
    ws.model
        .meshes
        .get(&("p".to_owned(), feature.to_owned()))
        .map(|m| m.hash.clone())
}

/// Whether the window has a mesh for every body of part `p`.
fn meshed(ws: &Workspace) -> bool {
    ws.part("p").is_some_and(|p| {
        p.features
            .iter()
            .all(|f| f.hash.is_none() || mesh_hash(ws, &f.id) == f.hash)
    })
}

#[test]
fn the_window_loads_the_model_and_its_meshes() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    assert_eq!(ws.model.default_unit, "mm");
    let part = ws.part("p").unwrap();
    let kinds: Vec<_> = part
        .features
        .iter()
        .map(|f| (f.id.as_str(), f.ty.as_deref()))
        .collect();
    assert_eq!(kinds, [("base", Some("box")), ("boss", Some("cylinder"))]);
    let base = &ws.model.meshes[&("p".to_owned(), "base".to_owned())];
    let mesh = base.mesh.as_ref().unwrap();
    assert_eq!(mesh.faces.len(), 6);
    assert_eq!(mesh.edges.len(), 12);
    assert_eq!(ws.model.fetched, 2);
    // Both bodies in one request, meshed side by side (#801).
    assert_eq!(ws.model.mesh_requests, 1);
}

/// #876: a part's bodies refined to another level go by the batch, one
/// request for both of this part's, meshed side by side, not one a body.
#[test]
fn level_refinements_go_by_the_batch() {
    use ryucad::mesh::Quality;
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    let level = if ws.model.base == Quality::Fine {
        Quality::Coarse
    } else {
        Quality::Fine
    };
    let keys: Vec<_> = ["base", "boss"]
        .map(|f| ("p".to_owned(), f.to_owned()))
        .into();
    ws.fetch_levels(keys.iter().map(|k| (k.clone(), level)).collect());
    assert_eq!(ws.model.level_requests, 1);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && keys.iter().all(|k| {
                let hash = ws.model.meshes[k].hash.clone();
                ws.model.levels.contains_key(&(hash, level))
            })
    }));
    // Each body and level once.
    ws.fetch_levels(keys.iter().map(|k| (k.clone(), level)).collect());
    assert_eq!(ws.model.level_requests, 1);
}

#[test]
fn an_edit_refetches_one_body() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    let (base, boss) = (mesh_hash(&ws, "base"), mesh_hash(&ws, "boss"));
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=4"]);
    assert!(ws.wait_until(WAIT, |ws| {
        mesh_hash(ws, "boss").is_some_and(|h| Some(h) != boss)
    }));
    assert_eq!(mesh_hash(&ws, "base"), base);
    assert_eq!(ws.model.fetched, 3);
}

#[test]
fn a_burst_of_edits_fetches_each_body_once() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    // The window reads nothing while the agent works, so every report
    // arrives before any mesh: each one names all the new bodies.
    for i in 0..5 {
        let origin = format!("--origin={},0,0", 30 * (i + 1));
        p.ok(&[
            "feature", "add", "p", "sphere", "--param", "radius=2", &origin,
        ]);
    }
    assert!(ws.wait_until(
        WAIT,
        |ws| ws.part("p").is_some_and(|p| p.features.len() == 7) && ws.idle() && meshed(ws)
    ));
    assert_eq!(ws.model.fetched, 2 + 5);
}

#[test]
fn failures_deletions_and_new_parts_show() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    // A torus whose tube swallows its hole fails to build.
    p.ok(&[
        "feature",
        "add",
        "p",
        "torus",
        "--id",
        "ring",
        "--param",
        "major_radius=1",
        "--param",
        "minor_radius=1",
    ]);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.part("p")
            .and_then(|p| p.feature("ring"))
            .is_some_and(|f| f.error.is_some() && f.ty.as_deref() == Some("torus"))
    }));
    p.ok(&["feature", "delete", "p", "boss"]);
    assert!(ws.wait_until(WAIT, |ws| mesh_hash(ws, "boss").is_none()
        && ws.part("p").unwrap().feature("boss").is_none()));
    p.ok(&["part", "create", "q"]);
    assert!(ws.wait_until(WAIT, |ws| ws.part("q").is_some()));
    p.ok(&["part", "delete", "q"]);
    assert!(ws.wait_until(WAIT, |ws| ws.part("q").is_none()));
}

#[test]
fn files_changed_behind_the_daemons_back_show() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    let file = p.root.join("parts/p/features/boss.json");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("3 mm", "2 mm")).unwrap();
    let boss = mesh_hash(&ws, "boss");
    assert!(ws.wait_until(WAIT, |ws| {
        mesh_hash(ws, "boss").is_some_and(|h| Some(h) != boss)
    }));
    // A broken part list breaks only its part.
    std::fs::write(p.root.join("parts/p/part.json"), "{").unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.part("p").is_some_and(|p| p.error.is_some())));
}

/// #2366: while the manifest is half written the window keeps what it
/// last drew, and it follows the files again by itself once it reads.
#[test]
fn a_half_written_manifest_leaves_the_picture_until_it_reads() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    let manifest = p.root.join("ryucad.json");
    let file = p.root.join("parts/p/features/boss.json");
    let whole = std::fs::read_to_string(&manifest).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    let boss = mesh_hash(&ws, "boss");
    assert!(boss.is_some());

    write_atomic(&manifest, &whole[..whole.len() / 2]).unwrap();
    write_atomic(&file, text.replace("3 mm", "2 mm")).unwrap();
    // The daemon has seen it, twice: it refuses whoever asks.
    for _ in 0..2 {
        assert_eq!(p.cli(&["rebuild"])["ok"], false);
    }
    ws.wait_until(Duration::from_millis(600), |_| false);
    assert!(!ws.lost && meshed(&ws), "{:?}", ws.errors);
    assert_eq!(mesh_hash(&ws, "boss"), boss);
    assert!(ws.errors.is_empty(), "{:?}", ws.errors);

    write_atomic(&manifest, &whole).unwrap();
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle() && meshed(ws) && mesh_hash(ws, "boss") != boss
    }));
}

#[test]
fn the_display_quality_refetches_every_mesh() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    let before = ws.model.meshes[&("p".to_owned(), "boss".to_owned())]
        .mesh
        .as_ref()
        .unwrap()
        .triangles
        .len();
    p.ok(&["config", "set", "display.quality", "fine"]);
    assert!(ws.wait_until(WAIT, |ws| ws.model.fetched == 4 && ws.idle() && meshed(ws)));
    let after = ws.model.meshes[&("p".to_owned(), "boss".to_owned())]
        .mesh
        .as_ref()
        .unwrap()
        .triangles
        .len();
    assert!(after > before, "{after} > {before}");
    p.ok(&["config", "set", "display.quality", "normal"]);
}

#[test]
fn the_history_follows_changes_and_commits() {
    let p = Project::new().with_part().committed();
    let mut ws = open(&p);
    let count = |ws: &Workspace, key: &str| {
        ws.activity
            .history
            .as_ref()
            .and_then(|h| h[key].as_array().map(Vec::len))
    };
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    ws.load_history();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.activity.history.is_some()));
    assert_eq!(count(&ws, "uncommitted"), Some(0));
    let before = count(&ws, "commits").unwrap();
    // An edit reads it again: the change is uncommitted.
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=4"]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && count(ws, "uncommitted") == Some(1)));
    // A commit from a terminal changes no project file: the tab reads the
    // history again once its reading is old enough, and not before.
    p.git(&["commit", "-q", "-am", "radius"]);
    let now = Instant::now();
    assert!(ws.history_shown(now) > Duration::ZERO);
    assert!(ws.idle());
    ws.history_shown(now + HISTORY_EVERY);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && count(ws, "commits") == Some(before + 1)));
    assert_eq!(count(&ws, "uncommitted"), Some(0));
}

#[test]
fn the_window_follows_appearance_and_previews_before_it_writes() {
    use ryucad_app::core::appearance::Preview;
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    assert!(ws.model.looks.is_empty(), "plain: no looks");
    // An agent colours the part: both its solids look so.
    p.ok(&["colour", "p", "--colour", "#ff0000"]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.model.looks.len() == 2));
    let base = ("p".to_owned(), "base".to_owned());
    assert_eq!(ws.model.looks[&base].base.colour, Some([1.0, 0.0, 0.0]));
    // A material's colour changes looks with no part's revision.
    p.ok(&[
        "materials",
        "set",
        "brass",
        "--density",
        "8.5 g/cm^3",
        "--colour",
        "#b5a642",
        "--default",
    ]);
    p.ok(&["colour", "p", "--material"]);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && ws.model.looks[&base]
                .base
                .colour
                .is_some_and(|c| c[2] < 0.5)
    }));
    // The Appearance window on the part: a dragged opacity previews,
    // writing nothing, and is written when let go.
    ws.open_appearance();
    assert_eq!(ws.view.appearance.target(), Some("p"));
    ws.preview_appearance(Preview {
        colour: None,
        opacity: Some(0.5),
    });
    assert!(ws.model.looks.values().all(|l| l.translucent()));
    let file = p.root.join("parts/p/appearance.json");
    assert!(!std::fs::read_to_string(&file).unwrap().contains("opacity"));
    ws.view.appearance.opacity = 0.5;
    ws.write_appearance("opacity");
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.view.appearance.dragging.is_none()));
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("\"opacity\": 0.5")
    );
    assert!(ws.model.looks.values().all(|l| l.translucent()));
    // A refusal stays in the window, and the preview goes.
    ws.view.appearance.targets = vec!["p/nothing".to_owned()];
    ws.preview_appearance(Preview {
        colour: Some([0.0, 0.0, 1.0]),
        opacity: None,
    });
    ws.write_appearance("colour");
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.view.appearance.error.is_some()));
    assert_eq!(
        ws.view.appearance.error.as_ref().unwrap().code,
        ryucad::error::Code::NotFound
    );
    ws.clear_appearance();
    ws.close_appearance();
    assert!(ws.model.looks.values().all(|l| l.translucent()));
}

/// `p` placed twice, `one` and `two`, in assembly `asm`: the project's
/// model.
fn assembled(p: &Project) {
    p.ok(&["part", "create", "asm", "--assembly"]);
    p.ok(&[
        "feature", "add", "asm", "instance", "--id", "one", "--of", "p",
    ]);
    p.ok(&[
        "feature", "add", "asm", "instance", "--id", "two", "--of", "p", "--origin", "50,0,0",
    ]);
}

#[test]
fn the_window_cuts_and_explodes_as_its_participant_does() {
    use ryucad::section::Plane;
    let p = Project::new().with_part();
    assembled(&p);
    let mut ws = open(&p);
    let two = ("asm".to_owned(), "two/base".to_owned());
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.model.meshes.contains_key(&two)));
    // An agent's plane goes to the window's human, and the window cuts.
    p.ok(&["section", "xy", "--offset", "3"]);
    let xy = Plane::new([0.0, 0.0, 0.003], [0.0, 0.0, 1.0]).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.view.sections.planes == [xy]));
    // The window's own: drawn at once, and the session's after.
    let lower = xy.moved(-0.001);
    ws.set_sections(vec![lower]);
    assert_eq!(ws.view.sections.planes, [lower]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert_eq!(ws.myself().unwrap().sections, [lower]);
    let got = p.ok(&["section"]);
    assert_eq!(got["sections"][0]["origin_m"][2], 0.002, "{got}");
    // An explode an agent shows moves `two` up where it is drawn.
    p.ok(&[
        "explode",
        "save",
        "asm",
        "apart",
        "--steps",
        r#"[{"instances": ["two"], "translate": [0, 0, 30]}]"#,
    ]);
    let before = ws.model.pose(&two).origin;
    p.ok(&["explode", "show", "apart"]);
    assert!(ws.wait_until(WAIT, |ws| ws.model.pose(&two).origin[2] > before[2] + 0.029));
    // The slider moves it at once, and is written when let go.
    ws.slide_explode(0.5);
    assert!((ws.model.pose(&two).origin[2] - before[2] - 0.015).abs() < 1e-12);
    ws.show_explode(None, Some(0.5), false);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && ws
                .myself()
                .and_then(|m| m.explode.clone())
                .is_some_and(|e| e.fraction == 0.5)
    }));
    // A step dragged out of the selection is written after the others.
    ws.select(
        vec!["asm/one".to_owned()],
        ryucad::live::SelectMode::Replace,
    );
    // Idle isn't enough: the session's note of the explode shown above
    // (its selection still empty) may land after the window's own
    // selection, and its note of the selection after the answer.
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.myself().is_some_and(|m| m.selection == ["asm/one"])));
    ws.start_step();
    let adding = ws
        .assembly
        .explodes
        .adding
        .as_mut()
        .expect("one is selected");
    assert_eq!(adding.instances, ["one"]);
    adding.axis = Some(0);
    adding.distance = -0.02;
    ws.finish_step();
    let file = p.root.join("parts/asm/explodes/apart.json");
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && std::fs::read_to_string(&file).unwrap().contains("-20 mm")));
    assert!(ws.wait_until(WAIT, |ws| {
        ws.assembly
            .explodes
            .list
            .first()
            .is_some_and(|e| e.resolved.len() == 2)
    }));
    // Its last step taken out, the explode goes.
    ws.remove_step(1);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && !std::fs::read_to_string(&file).unwrap().contains("-20 mm")));
    assert!(ws.wait_until(WAIT, |ws| {
        ws.assembly
            .explodes
            .list
            .first()
            .is_some_and(|e| e.resolved.len() == 1)
    }));
    ws.remove_step(0);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && !file.exists()));
    p.ok(&["explode", "show", "--off"]);
    assert!(ws.wait_until(WAIT, |ws| ws.model.pose(&two).origin == before));
}

#[test]
fn a_waited_setting_is_saved_when_it_returns() {
    // A closing window waits for its tiles' last save (11.B review): the
    // daemon has written it by the time the wait returns.
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    let layout = serde_json::json!({"format": 1, "root": {"tile": "viewport"}});
    assert!(ws.set_config_waiting("ui.layout", layout.clone(), WAIT));
    assert_eq!(p.ok(&["config", "get", "ui.layout"])["value"], layout);
    // Every test shares the preferences.
    p.ok(&["config", "set", "ui.layout", "{}"]);
}

#[test]
fn a_waited_setting_gives_up_on_a_stopped_daemon() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    p.ok(&["daemon", "stop"]);
    let t = Instant::now();
    let answered =
        ws.set_config_waiting("ui.layout", serde_json::json!({}), Duration::from_secs(2));
    assert!(!answered);
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

/// A project of `n` parts, each a box with a hole cut through it: a
/// doctor or check that walks them takes a while in a debug build.
fn many_parts(n: usize) -> Project {
    let p = Project::new();
    for i in 0..n {
        let part = format!("p{i}");
        p.ok(&["part", "create", &part]);
        p.ok(&[
            "feature", "add", &part, "box", "--id", "b", "--param", "x=10", "--param", "y=20",
            "--param", "z=5",
        ]);
        p.ok(&[
            "feature",
            "add",
            &part,
            "cylinder",
            "--id",
            "c",
            "--param",
            "radius=2",
            "--param",
            "height=30",
            "--operation",
            "cut",
            "--target",
            "b",
        ]);
    }
    p
}

#[test]
fn the_windows_long_request_reports_progress_and_cancels() {
    let p = many_parts(24);
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    ws.diagnose();
    // Its first progress line: the daemon is running it.
    assert!(ws.wait_until(WAIT, |ws| {
        ws.progress.oldest().is_some_and(|m| m.running.total > 0)
    }));
    let m = ws.progress.oldest().unwrap();
    assert_eq!(
        (m.label.as_str(), m.running.unit.as_str()),
        ("Running doctor", "parts")
    );
    ws.cancel();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    let e = ws.errors.last().expect("the doctor's answer");
    assert_eq!(e.code, ryucad::error::Code::Cancelled, "{e:?}");
    assert!(ws.progress.oldest().is_none());
    let t = ws.toasts.shown().last().unwrap();
    assert!(t.text.starts_with("Cancelled"), "{t:?}");
    // Asked again, it runs to the end: the cancel left nothing behind.
    ws.diagnose();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    assert!(ws.session.doctor.is_some());
}

#[test]
fn an_agents_edits_make_one_toast_with_show() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && meshed(ws)));
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=4"]);
    assert!(ws.wait_until(WAIT, |ws| !ws.toasts.shown().is_empty()));
    let t = &ws.toasts.shown()[0];
    assert_eq!(t.who.as_deref(), Some("agent"));
    assert_eq!(t.text, "edited boss in p");
    assert_eq!(
        t.actions[0],
        ryucad_app::core::toast::Action::Show(vec!["p/boss".into()])
    );
}

#[test]
fn a_lost_daemon_is_a_toast_until_it_comes_back() {
    let p = Project::new().with_part();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    p.ok(&["daemon", "stop"]);
    assert!(ws.wait_until(WAIT, |ws| ws.lost));
    let lost = ws.toasts.shown().last().unwrap().clone();
    assert_eq!(lost.kind, ryucad_app::core::toast::Kind::Error);
    ws.retry_now();
    let deadline = Instant::now() + WAIT;
    while ws.lost && Instant::now() < deadline {
        ws.pump();
        ws.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!ws.lost);
    assert_eq!(
        ws.toasts.shown().last().unwrap().text,
        "Connected to the daemon again"
    );
}

#[test]
fn a_window_opens_in_view_and_its_mode_is_its_participants() {
    use ryucad_app::core::modes::Mode;
    let p = Project::new().with_part();
    let mut ws = Workspace::open(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert_eq!(ws.session.mode, Mode::View);
    assert!(ws.wait_until(WAIT, |ws| ws.myself().is_some_and(|m| m.mode == Mode::View)));
    ws.set_mode(Mode::Annotate);
    assert_eq!(ws.session.mode, Mode::Annotate);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.myself().is_some_and(|m| m.mode == Mode::Annotate)
    }));
    // An agent sees it.
    let list = p.ok(&["participants"]);
    let me = list["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == ws.me())
        .unwrap()
        .clone();
    assert_eq!(me["mode"], "annotate");
}

#[test]
fn the_move_tool_previews_and_writes_a_typed_move() {
    use ryucad_app::core::mover::Grip;
    let p = common::two_bolts();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |w| w.idle()
        && w.model.middles("frame").contains_key("b2")));
    ws.start_move("frame", "b2").expect("b2 is free");
    ws.assembly.mover.as_mut().unwrap().grip = Some(Grip::Arrow(0));
    ws.type_move("20");
    ws.preview_move();
    assert!(ws.wait_until(WAIT, |w| !w.model.preview.is_empty()));
    ws.send_move();
    assert!(ws.assembly.mover.is_none());
    let moved = |p: &Project| {
        let shown = p.ok(&["feature", "show", "frame", "b2"]);
        shown["pose"]["origin_m"][0].as_f64().unwrap()
    };
    let t = Instant::now();
    while (moved(&p) - 0.06).abs() > 1e-9 {
        assert!(t.elapsed() < WAIT, "from 40 mm to 60 mm: {}", moved(&p));
        ws.wait_until(Duration::from_millis(200), |_| false);
    }
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.model.preview.is_empty()));
    // A fixed instance has no handles, and says why.
    assert_eq!(
        ws.start_move("frame", "b1"),
        Err("b1 is fixed: free it with --fixed false to move it".to_owned())
    );
    // Cancelling draws it where it is again.
    ws.start_move("frame", "b2").unwrap();
    ws.assembly.mover.as_mut().unwrap().grip = Some(Grip::Ring(2));
    ws.type_move("90");
    ws.preview_move();
    assert!(ws.wait_until(WAIT, |w| !w.model.preview.is_empty()));
    ws.cancel_move();
    assert!(ws.model.preview.is_empty() && ws.assembly.mover.is_none());
}

#[test]
fn the_mate_dialog_previews_and_adds_a_mate() {
    use ryucad_app::core::mating::Form;
    let (p, top, foot) = common::plate_and_bolt();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.model.middles("frame").len() == 2));
    ws.open_mate("frame", Some("pin"));
    ws.mate_pick(&foot).unwrap();
    // Both picks on one instance are refused in the dialog.
    assert!(ws.mate_pick(&foot).is_err());
    assert!(ws.assembly.mating.as_ref().unwrap().note.is_some());
    ws.mate_pick(&top).unwrap();
    {
        let d = ws.assembly.mating.as_mut().unwrap();
        d.form = Form::Revolute;
        d.flip = true;
    }
    ws.preview_mate();
    assert!(ws.wait_until(WAIT, |w| {
        w.assembly.mating.as_ref().is_some_and(|d| d.addable())
    }));
    assert!(
        !ws.model.preview.is_empty(),
        "the pin drawn where the mate puts it"
    );
    // Nothing written by the preview.
    assert!(
        !p.ok(&["feature", "list", "frame"])
            .to_string()
            .contains("\"mate\"")
    );
    ws.add_mate();
    assert!(ws.assembly.mating.is_none());
    let t = Instant::now();
    while !p
        .ok(&["feature", "list", "frame"])
        .to_string()
        .contains("\"mate\"")
    {
        assert!(t.elapsed() < WAIT, "no mate written");
        ws.wait_until(Duration::from_millis(200), |_| false);
    }
    // A form a face pair can't take is the daemon's refusal: Add stays off.
    ws.open_mate("frame", None);
    ws.mate_pick(&foot).unwrap();
    ws.mate_pick(&foot.replace("frame/pin/", "frame/base/"))
        .ok();
    assert!(ws.wait_until(WAIT, |w| {
        w.assembly.mating.as_ref().is_some_and(|d| !d.waiting)
    }));
    let d = ws.assembly.mating.as_ref().unwrap();
    assert!(d.refusal.is_some() && !d.addable(), "{d:?}");
    ws.close_mate();
    assert!(ws.assembly.mating.is_none());
}

/// Notifications taken in one poll ask each reader once (#849): three
/// `model.changed` waiting when the window polls cost one doctor, not two
/// (one, then one more for the "again").
#[test]
fn notifications_in_one_poll_ask_the_doctor_once() {
    let p = Project::new();
    p.ok(&["part", "create", "p"]);
    let mut ws = open(&p);
    ws.diagnose();
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.session.doctor.is_some()));
    let doctors = |p: &Project| methods(p)["doctor"]["count"].as_u64().unwrap_or(0);
    let before = doctors(&p);
    // Three writes, each published on its own (the daemon goes quiet
    // between them), while the window doesn't poll.
    for r in 5..8 {
        p.ok(&[
            "feature",
            "add",
            "p",
            "sphere",
            "--id",
            &format!("s{r}"),
            "--param",
            &format!("radius={r}"),
        ]);
        std::thread::sleep(Duration::from_millis(500));
    }
    ws.pump();
    // Asked once the project has gone quiet (`DOCTOR_QUIET`).
    assert!(ws.wait_until(WAIT, |w| w.idle() && !w.doctor_pending()));
    assert!(ws.wait_until(WAIT, |w| w.idle()));
    assert_eq!(doctors(&p) - before, 1);
}

/// A pending doctor's report has a repaint deadline (#849): the window
/// keeps frames coming until it is asked, so a burst's last report isn't
/// left waiting for the mouse.
#[test]
fn a_pending_doctor_has_a_deadline() {
    let p = Project::new();
    p.ok(&["part", "create", "p"]);
    let mut ws = open(&p);
    ws.diagnose();
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.session.doctor.is_some()));
    assert!(!ws.doctor_pending());
    assert_eq!(ws.doctor_due(Instant::now()), None);
    p.ok(&[
        "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=5",
    ]);
    assert!(ws.wait_until(WAIT, |w| w.doctor_pending()));
    let d = ws
        .doctor_due(Instant::now())
        .expect("a deadline while pending");
    assert!(
        d <= ryucad_app::core::workspace::session::DOCTOR_QUIET,
        "{d:?}"
    );
    assert!(ws.wait_until(WAIT, |w| w.idle() && !w.doctor_pending()));
    assert_eq!(ws.doctor_due(Instant::now()), None);
}

/// In a script's burst, a window polled as its frames poll it asks each
/// reader at most about once per publish (#849): counted by the daemon's
/// `--timings`, so the bound is the same on any machine.
#[test]
fn a_burst_costs_each_reader_about_one_request_per_publish() {
    let p = Project::new();
    p.ok(&["part", "create", "p"]);
    let mut ws = open(&p);
    ws.diagnose();
    ws.show_part("p");
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.session.doctor.is_some()));
    let root = p.root.clone();
    let script = std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        let mut child = common::ryucad_cmd(&ryucad().exe)
            .args(["session", "--stdio"])
            .current_dir(&root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        for i in 0..60 {
            let line = serde_json::json!({"jsonrpc": "2.0", "id": i, "method": "feature.add",
                "params": {"part": "p", "id": format!("s{i:02}"), "type": "box",
                           "params": {"x": 1 + i % 4, "y": 1, "z": 1},
                           "placement": {"origin": [i * 10, 0, 0]}}});
            writeln!(stdin, "{line}").unwrap();
            let mut a = String::new();
            out.read_line(&mut a).unwrap();
            assert!(a.contains("\"result\""), "{a}");
        }
        drop(stdin);
        assert!(child.wait().unwrap().success());
    });
    while !script.is_finished() {
        ws.pump();
        ws.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(16));
    }
    script.join().unwrap();
    // The last publish, and the window's reads after it.
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        ws.wait_until(WAIT, |w| w.idle() && !w.doctor_pending()),
        "not settled: {}",
        ws.waiting_on()
    );
    assert!(ws.wait_until(WAIT, |w| w.idle()), "{}", ws.waiting_on());
    let t = methods(&p);
    let n = |m: &str| t[m]["count"].as_u64().unwrap_or(0);
    let publishes = t["daemon.publish"]["publishes"].as_u64().unwrap_or(0);
    assert!(publishes >= 1, "{t}");
    for m in ["doctor", "appearance.get", "drawing.list", "holes.list"] {
        assert!(
            n(m) <= publishes + 3,
            "{m}: {} for {publishes} publishes: {t}",
            n(m)
        );
    }
    assert!(
        n("rebuild") <= publishes + 4,
        "rebuild: {}: {t}",
        n("rebuild")
    );
}

/// A window reads the colours again only when a change can touch what it
/// shows: not for a part outside the assembly, but for one in it, for a
/// new part once it is in it, and for a second assembly that takes the
/// first (#2612).
#[test]
fn colours_are_read_again_only_for_what_is_shown() {
    let p = Project::new();
    let ball = |part: &str, id: &str, r: u32| {
        let radius = format!("radius={r}");
        p.ok(&[
            "feature", "add", part, "sphere", "--id", id, "--param", &radius,
        ]);
    };
    for part in ["in", "out"] {
        p.ok(&["part", "create", part]);
        ball(part, "s", 5);
    }
    p.ok(&["part", "create", "top", "--assembly"]);
    p.ok(&[
        "feature", "add", "top", "instance", "--id", "one", "--of", "in",
    ]);
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.model.shown() == ["top"]));
    let read = || methods(&p)["appearance.get"]["count"].as_u64().unwrap_or(0);
    // What a change makes the window ask, once its report is in.
    let mut after = |change: &dyn Fn(), came: &dyn Fn(&Workspace) -> bool| {
        let before = read();
        change();
        assert!(
            ws.wait_until(WAIT, |w| came(w) && w.idle()),
            "{}",
            ws.waiting_on()
        );
        read() - before
    };
    let features = |part: &'static str, n: usize| {
        move |w: &Workspace| w.model.listed.get(part).is_some_and(|l| l.features == n)
    };
    assert_eq!(after(&|| ball("out", "t", 3), &features("out", 2)), 0);
    assert!(after(&|| ball("in", "t", 3), &features("in", 2)) > 0);
    // Coloured from outside: the shown sphere turns.
    let red = |w: &Workspace| {
        w.model
            .looks
            .values()
            .any(|l| l.base.colour == Some([1.0, 0.0, 0.0]))
    };
    let colour = || {
        p.ok(&["colour", "in", "--colour", "#ff0000"]);
    };
    assert!(after(&colour, &red) > 0);
    let make = || {
        p.ok(&["part", "create", "new"]);
    };
    // A new part outside it is read for or not: the window can't tell where
    // it is when its change comes before the part list that names it, and
    // the two come on connections of their own (#2832). Both orders are
    // held in `core::workspace::tests`.
    after(&make, &features("new", 0));
    let place = || {
        ball("new", "s", 2);
        p.ok(&[
            "feature", "add", "top", "instance", "--id", "two", "--of", "new",
        ]);
    };
    let placed =
        |w: &Workspace| (w.part("top")).is_some_and(|t| t.features.iter().any(|f| f.id == "two"));
    assert!(after(&place, &placed) > 0);
    p.ok(&["part", "create", "over", "--assembly"]);
    p.ok(&[
        "feature", "add", "over", "instance", "--id", "t", "--of", "top",
    ]);
    // Its solids' colours are read under the assembly now shown, which the
    // part list may show before the change that has them read comes.
    assert!(ws.wait_until(WAIT, |w| {
        w.idle()
            && w.model.shown() == ["over"]
            && w.model.looks.keys().any(|(part, _)| part == "over")
    }));
}

/// Whatever changes a colour the window shows reaches it, though it asks
/// only when one may have changed (#2612): the shown part's own, an entry
/// of an assembly inside the shown one, the shown assembly's own over an
/// instance, an undo, a branch checked out, and a file edited by hand.
#[test]
fn every_kind_of_change_to_a_shown_colour_reaches_the_window() {
    let p = Project::new().committed();
    p.ok(&["part", "create", "in"]);
    p.ok(&[
        "feature", "add", "in", "sphere", "--id", "s", "--param", "radius=5",
    ]);
    for (part, id, of) in [("mid", "one", "in"), ("top", "sub", "mid")] {
        p.ok(&["part", "create", part, "--assembly"]);
        p.ok(&["feature", "add", part, "instance", "--id", id, "--of", of]);
    }
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.model.shown() == ["top"]));
    assert!(ws.model.looks.is_empty(), "plain: no looks");
    let mut shows = |what: &str, colour: [f32; 3]| {
        assert!(
            ws.wait_until(WAIT, |w| {
                let mut looks = w.model.looks.values().peekable();
                w.idle() && looks.peek().is_some() && looks.all(|l| l.base.colour == Some(colour))
            }),
            "{what}: {:?}, {}",
            ws.model.looks,
            ws.waiting_on()
        );
    };
    const RED: [f32; 3] = [1.0, 0.0, 0.0];
    const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
    const BLUE: [f32; 3] = [0.0, 0.0, 1.0];
    p.ok(&["colour", "in", "--colour", "#ff0000"]);
    shows("the part's own", RED);
    p.ok(&["colour", "mid/one", "--colour", "#00ff00"]);
    shows("the inner assembly's entry", GREEN);
    p.ok(&["colour", "top/sub", "--colour", "#0000ff"]);
    shows("the shown assembly's over its instance", BLUE);
    let commit = |m: &str| {
        p.git(&["add", "-A"]);
        p.git(&["commit", "-q", "-m", m]);
    };
    commit("blue");
    p.git(&["branch", "arm"]);
    let log = p.ok(&["activity"]);
    let last = log["entries"].as_array().unwrap().last().unwrap();
    p.ok(&["undo", "--entry", &last["seq"].to_string()]);
    shows("undone", GREEN);
    commit("green");
    p.ok(&["switch", "arm"]);
    shows("the branch checked out", BLUE);
    let file = p.root.join("parts/top/appearance.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("#0000ff"), "{text}");
    std::fs::write(&file, text.replace("#0000ff", "#ff0000")).unwrap();
    shows("edited by hand", RED);
    // The part's own file, as Git leaves it: the same way.
    p.git(&["checkout", "-q", "--", "."]);
    shows("put back by Git", BLUE);
}

/// Sends `calls` one after another through one `ryucad session --stdio`,
/// each once the last is answered.
fn run_script(root: &std::path::Path, calls: &[(&str, serde_json::Value)]) {
    use std::io::{BufRead, Write};
    let mut child = common::ryucad_cmd(&ryucad().exe)
        .args(["session", "--stdio"])
        .current_dir(root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    for (i, (method, params)) in calls.iter().enumerate() {
        let line = json!({"jsonrpc": "2.0", "id": i, "method": method, "params": params});
        writeln!(stdin, "{line}").unwrap();
        let mut a = String::new();
        out.read_line(&mut a).unwrap();
        assert!(a.contains("\"result\""), "{method}: {a}");
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

/// A script sets a parameter, then makes and colours a part, faster than
/// the window reads: the part list the parameter had it ask for names the
/// part before `model.changed` does. Its colour shows all the same, and so
/// does the next (#2612).
#[test]
fn a_part_a_script_makes_and_colours_is_drawn_so() {
    let p = Project::new();
    for part in ["a", "b"] {
        p.ok(&["part", "create", part]);
    }
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.model.listed.len() == 2));
    for round in 0..4 {
        let part = format!("made{round}");
        let calls = [
            (
                "param.set",
                json!({"scope": "project", "parameters": {"unused": format!("{} mm", round + 1)}}),
            ),
            ("part.create", json!({"part": part})),
            (
                "feature.add",
                json!({"part": part, "type": "sphere", "id": "s", "params": {"radius": 5}}),
            ),
            (
                "appearance.set",
                json!({"entities": [part], "colour": "#ff0000"}),
            ),
        ];
        let root = p.root.clone();
        let script = std::thread::spawn(move || run_script(&root, &calls));
        while !script.is_finished() {
            ws.pump();
            ws.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(16));
        }
        script.join().unwrap();
        let key = (part.clone(), "s".to_owned());
        let mut drawn = |what: &str, colour: [f32; 3]| {
            assert!(
                ws.wait_until(WAIT, |w| {
                    let look = w.model.looks.get(&key);
                    w.idle() && look.is_some_and(|l| l.base.colour == Some(colour))
                }),
                "{part} {what}: {:?}",
                ws.model.looks
            );
        };
        drawn("as the script coloured it", [1.0, 0.0, 0.0]);
        p.ok(&["colour", &part, "--colour", "#0000ff"]);
        drawn("coloured again", [0.0, 0.0, 1.0]);
    }
}

/// Runs `n` box writes (cheap to mesh, #1138) through one `ryucad
/// session --stdio`, spread over `parts`, while `ws` is polled as a
/// window's frames poll it; then waits
/// for the last publish and the reads after it. Returns the burst's
/// seconds, the daemon's timings by method, and the burst's pauses: the
/// gaps between one write's answer and the next of `DOCTOR_QUIET` or more
/// (a slow runner's stalls, #1030).
fn burst(
    p: &Project,
    ws: &mut Workspace,
    parts: &[&str],
    n: usize,
) -> (f64, serde_json::Value, usize) {
    let root = p.root.clone();
    let parts: Vec<String> = parts.iter().map(|s| s.to_string()).collect();
    let t = Instant::now();
    let script = std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        let mut child = common::ryucad_cmd(&ryucad().exe)
            .args(["session", "--stdio"])
            .current_dir(&root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut answered = Vec::with_capacity(n);
        for i in 0..n {
            let line = serde_json::json!({"jsonrpc": "2.0", "id": i, "method": "feature.add",
                "params": {"part": parts[i % parts.len()], "id": format!("b{i:02}"),
                           "type": "box", "params": {"x": 1 + i % 4, "y": 1, "z": 1},
                           "placement": {"origin": [i * 10, 0, 0]}}});
            writeln!(stdin, "{line}").unwrap();
            let mut a = String::new();
            out.read_line(&mut a).unwrap();
            assert!(a.contains("\"result\""), "{a}");
            answered.push(Instant::now());
        }
        drop(stdin);
        assert!(child.wait().unwrap().success());
        answered
    });
    while !script.is_finished() {
        ws.pump();
        ws.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(16));
    }
    let answered = script.join().unwrap();
    let quiet_for = ryucad_app::core::workspace::session::DOCTOR_QUIET;
    let pauses = answered
        .windows(2)
        .filter(|w| w[1] - w[0] >= quiet_for)
        .count();
    let secs = t.elapsed().as_secs_f64();
    let quiet = Instant::now();
    while quiet.elapsed() < Duration::from_millis(1500) {
        ws.pump();
        ws.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(16));
    }
    assert!(
        ws.wait_until(WAIT, |w| w.idle() && !w.doctor_pending()),
        "not settled: {}",
        ws.waiting_on()
    );
    assert!(ws.wait_until(WAIT, |w| w.idle()), "{}", ws.waiting_on());
    let t = methods(p);
    (secs, t, pauses)
}

/// A burst over several parts the window holds costs one rebuild per
/// poll, not one per part a publish names (#849).
#[test]
fn a_burst_over_parts_is_read_in_one_rebuild_per_poll() {
    let p = Project::new();
    for part in ["p", "q", "r"] {
        p.ok(&["part", "create", part]);
    }
    let mut ws = open(&p);
    ws.diagnose();
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.model.listed.len() == 3));
    let (_, t, _) = burst(&p, &mut ws, &["p", "q", "r"], 60);
    let n = |m: &str| t[m]["count"].as_u64().unwrap_or(0);
    let publishes = t["daemon.publish"]["publishes"].as_u64().unwrap_or(0);
    assert!(publishes >= 1, "{t}");
    // Three parts a publish: one rebuild each would be three times this.
    assert!(
        n("rebuild") <= publishes + 4,
        "rebuild: {} for {publishes} publishes: {t}",
        n("rebuild")
    );
}

/// A burst asks the doctor once it goes quiet (`DOCTOR_QUIET`, #849):
/// still once at its end, not once a publish in the middle of it.
#[test]
fn a_burst_asks_the_doctor_once_it_goes_quiet() {
    let p = Project::new();
    p.ok(&["part", "create", "p"]);
    let mut ws = open(&p);
    ws.diagnose();
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.session.doctor.is_some()));
    let before = methods(&p)["doctor"]["count"].as_u64().unwrap_or(0);
    let (secs, t, pauses) = burst(&p, &mut ws, &["p"], 60);
    let doctors = t["doctor"]["count"].as_u64().unwrap_or(0) - before;
    let publishes = t["daemon.publish"]["publishes"].as_u64().unwrap_or(0);
    // One at the end; a second only if the burst paused long enough, and
    // one more for each pause the burst made itself (a slow runner's
    // stalls of DOCTOR_QUIET or more, #1030).
    let most = 2 + pauses as u64;
    assert!(
        (1..=most).contains(&doctors),
        "{doctors} doctors in {secs:.1} s, {publishes} publishes, {pauses} pauses: {t}"
    );
}

/// #1756: a change with the Branches tab read reads `branch.list` once:
/// the tab's reading serves the status line's branch too.
#[test]
fn a_change_with_the_branches_tab_read_lists_the_branches_once() {
    let p = Project::new().with_part().committed();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |w| w.idle()));
    ws.load_branches();
    assert!(ws.wait_until(WAIT, |w| w.idle() && w.branches.list.is_some()));
    let lists = |p: &Project| methods(p)["branch.list"]["count"].as_u64().unwrap_or(0);
    let before = lists(&p);
    p.ok(&["feature", "edit", "p", "base", "--param", "x=13"]);
    let now = p.ok(&["part", "list"])["parts"][0]["revision"].clone();
    assert!(ws.wait_until(WAIT, |w| w.part("p").is_some_and(|q| q.revision == now)));
    assert!(ws.wait_until(WAIT, |w| w.idle()));
    assert_eq!(lists(&p) - before, 1);
}

/// `daemon.hold`: another client's request that keeps the daemon's lock.
struct Hold(u64);

impl ryucad::client::Call for Hold {
    fn method(&self) -> String {
        "daemon.hold".to_owned()
    }
    fn params(&self) -> serde_json::Value {
        json!({"ms": self.0})
    }
}

/// The project's daemon, started by the test so that it makes no mesh
/// while the file `held` is there, and takes `daemon.hold`.
fn start_held(p: &Project, held: &std::path::Path) {
    use ryucad::client::Connection;
    let endpoint = ryucad::endpoint::Endpoint::for_project(&p.root).unwrap();
    // Nothing else has asked this project's daemon anything yet.
    assert!(Connection::connect(&endpoint).is_err());
    let mut daemon = common::ryucad_cmd(&ryucad().exe)
        .arg("-C")
        .arg(&p.root)
        .args(["daemon", "run"])
        .current_dir(std::env::temp_dir())
        .env(ryucad::mesh::TEST_HOLD_VAR, held)
        .env(ryucad::daemon::TEST_HOLD_VAR, "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // Reaped whenever it goes.
    std::thread::spawn(move || daemon.wait());
    let t = Instant::now();
    while Connection::connect(&endpoint).is_err() {
        assert!(t.elapsed() < WAIT, "the daemon didn't start");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// #2574: Cancel while a part's meshes load stops them, says so, and the
/// rest load when asked for. The daemon makes no mesh until the test lets
/// it, so each Cancel comes before the first is made, however slow the
/// machine.
#[test]
fn cancelled_meshes_stay_out_until_asked_for() {
    let p = Project::new();
    let mut ops = Vec::new();
    for i in 0..6 {
        ops.push(
            json!({"method": "feature.add", "params": {"part": "p", "type": "box",
            "id": format!("a{i}"), "params": {"x": 5 + i, "y": 5, "z": 5}}}),
        );
    }
    let mut s = ryucad::session::Session::open(&p.root).unwrap();
    for (m, v) in [
        ("part.create", json!({"part": "p"})),
        ("batch", json!({"ops": ops})),
    ] {
        let req = ryucad::proto::Request::from_rpc(m, Some(v)).unwrap();
        ryucad::server::handle(&mut s, req).unwrap_or_else(|e| panic!("{m}: {e} {}", e.details));
    }
    drop(s);
    let held = p.root.with_file_name("held");
    std::fs::write(&held, "").unwrap();
    start_held(&p, &held);
    let wait = Duration::from_secs(120);
    let mut ws = open(&p);
    // Meshing is what Cancel is for: the oldest long request.
    let meshing = |ws: &Workspace| {
        let oldest = ws.progress.oldest();
        oldest.is_some_and(|m| m.label.starts_with("Meshing"))
    };
    assert!(ws.wait_until(wait, meshing));
    ws.cancel();
    assert!(ws.wait_until(wait, Workspace::idle));
    assert!(ws.model.meshes.is_empty(), "none was made");
    assert_eq!(ws.model.mesh_requests, 2, "none asked for again");
    let codes: Vec<_> = ws.errors.iter().map(|e| e.code).collect();
    assert_eq!(codes, [ryucad::error::Code::Cancelled]);
    let toast = ws.toasts.shown().last().unwrap();
    assert_eq!(toast.text, "Loading p was cancelled");
    let load = ryucad_app::core::toast::Action::Load("p".into());
    assert_eq!(toast.actions, [load]);
    // Asked for again and cancelled at once, perhaps before the daemon has
    // the requests, while another holds its lock.
    let endpoint = ryucad::endpoint::Endpoint::for_project(&p.root).unwrap();
    let mut other = ryucad::client::Connection::connect(&endpoint).unwrap();
    let holding = std::thread::spawn(move || other.call(&Hold(1500)).map(|_| ()));
    std::thread::sleep(Duration::from_millis(300));
    ws.load_branch_list();
    ws.fetch_lacking("p");
    assert!(meshing(&ws));
    ws.cancel();
    assert!(ws.wait_until(wait, Workspace::idle), "the cancel was lost");
    holding.join().unwrap().unwrap();
    assert!(ws.model.meshes.is_empty());
    assert_eq!(ws.model.mesh_requests, 4);
    std::fs::remove_file(&held).unwrap();
    // Someone's edit loads what it changed, not what was cancelled.
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=5", "--param", "y=5", "--param",
        "z=5",
    ]);
    assert!(ws.wait_until(wait, |ws| ws.idle() && mesh_hash(ws, "b").is_some()));
    ws.tick(Instant::now());
    assert_eq!(ws.model.meshes.len(), 1);
    let offers = |ws: &Workspace| {
        ws.toasts
            .shown()
            .iter()
            .any(|t| t.text.starts_with("Loading"))
    };
    assert!(offers(&ws));
    // What the toast's link does.
    ws.fetch_lacking("p");
    assert!(ws.wait_until(wait, |ws| ws.idle() && ws.model.meshes.len() == 7));
    ws.tick(Instant::now());
    assert!(!offers(&ws), "nothing is left to load");
}
