//! A window whose daemon goes away keeps what it shows and reconnects.

mod common;

use common::{Project, ryucad};
use ryucad_app::core::drawings::Pick;
use ryucad_app::core::workspace::Workspace;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(30);

/// Runs the window's frame loop (pump and tick) until `done` holds.
fn frames(ws: &mut Workspace, done: impl Fn(&Workspace) -> bool) {
    let t = Instant::now();
    while !done(ws) {
        assert!(t.elapsed() < WAIT, "timed out");
        ws.pump();
        ws.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn boss_hash(ws: &Workspace) -> Option<String> {
    ws.model
        .meshes
        .get(&("p".to_owned(), "boss".to_owned()))
        .map(|m| m.hash.clone())
}

#[test]
fn a_lost_daemon_is_replaced_and_the_window_catches_up() {
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    frames(&mut ws, |ws| ws.idle() && ws.model.meshes.len() == 2);
    let (before, me) = (boss_hash(&ws), ws.me().to_owned());
    // The window's camera, shared before the daemon goes.
    let camera = ryucad::view::frame(
        [0.0; 3],
        [0.01; 3],
        ryucad::view::StandardView::Front,
        ryucad::view::DEFAULT_PROJECTION,
    );
    ws.share_camera(&camera);
    frames(&mut ws, |ws| {
        ws.session
            .people
            .get(ws.me())
            .is_some_and(|m| m.camera.is_some())
    });
    p.ok(&["daemon", "stop"]);
    frames(&mut ws, |ws| ws.lost);
    // The last state stays on screen while the window is lost.
    assert_eq!(ws.model.meshes.len(), 2);
    assert!(ws.retry_at().is_some());
    // Changes made meanwhile, without any daemon.
    p.ok(&[
        "--no-daemon",
        "feature",
        "edit",
        "p",
        "boss",
        "--param",
        "radius=2",
    ]);
    p.ok(&["--no-daemon", "part", "create", "q"]);
    frames(&mut ws, |ws| {
        !ws.lost && ws.part("q").is_some() && boss_hash(ws).is_some_and(|h| Some(h) != before)
    });
    assert_ne!(ws.me(), me);
    assert!(ws.session.people.get(ws.me()).is_some());
    // The new session hears the window's camera again, unmoved.
    frames(&mut ws, |ws| {
        ws.session
            .people
            .get(ws.me())
            .is_some_and(|m| m.camera.is_some())
    });
    // While it was away a part went: it goes from the window too.
    p.ok(&["daemon", "stop"]);
    frames(&mut ws, |ws| ws.lost);
    p.ok(&["--no-daemon", "part", "delete", "q"]);
    frames(&mut ws, |ws| {
        !ws.lost && ws.idle() && ws.part("q").is_none()
    });
    // #732: connected again, the lost daemon's toast is gone.
    assert!(
        ws.toasts
            .shown()
            .iter()
            .all(|t| t.text != ryucad_app::core::toast::LOST),
        "{:?}",
        ws.toasts
            .shown()
            .iter()
            .map(|t| &t.text)
            .collect::<Vec<_>>()
    );
}

#[test]
fn panels_asked_for_while_the_daemon_went_come_back() {
    let p = Project::new().with_sketch();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    frames(&mut ws, |ws| ws.idle() && ws.part("p").is_some());
    // The parameters asked for as the daemon goes: never answered.
    p.ok(&["daemon", "stop"]);
    ws.show_params(Some("p"));
    frames(&mut ws, |ws| ws.lost);
    frames(&mut ws, |ws| {
        !ws.lost && ws.idle() && ws.parameters.params.is_some()
    });
    // A save lost the same way leaves what was typed, ready to save again.
    p.ok(&["daemon", "stop"]);
    let params = ws.parameters.params.as_mut().unwrap();
    let row = params
        .params
        .iter_mut()
        .find(|r| r.field.name == "width")
        .unwrap();
    row.field.text = "25 mm".into();
    ws.save_params();
    frames(&mut ws, |ws| ws.lost);
    frames(&mut ws, |ws| !ws.lost && ws.idle());
    let params = ws.parameters.params.as_ref().unwrap();
    assert!(!params.saving);
    assert!(params.dirty());
}

/// A drawing's write that was never answered doesn't hold back the next
/// (#2540).
#[test]
fn a_drawing_is_written_again_after_the_daemon_went_during_a_write() {
    let p = Project::new().with_drawing();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    ws.open_drawing("p", "d");
    frames(&mut ws, |ws| ws.idle() && ws.drawings.sheet.is_some());
    let at = |ws: &Workspace| ws.drawings.sheet.as_ref().unwrap().view("v1").unwrap().at;
    let (v1, from) = (Pick::View("v1".into()), at(&ws));
    p.ok(&["daemon", "stop"]);
    ws.drag_drawing(&v1, [10.0, 0.0]);
    assert!(ws.drawings.writing());
    frames(&mut ws, |ws| ws.lost);
    assert!(!ws.drawings.writing());
    frames(&mut ws, |ws| !ws.lost && ws.idle());
    // Connected again, a window is in View.
    ws.set_mode(ryucad_app::core::modes::Mode::Edit);
    ws.drag_drawing(&v1, [0.0, 7.0]);
    frames(&mut ws, |ws| ws.idle());
    assert_eq!(at(&ws), [from[0], from[1] + 7.0]);
    assert_eq!(ws.drawings.note, None);
}

#[test]
fn a_reconnected_window_keeps_its_focus() {
    // #100: the window showed the project's model again.
    let p = Project::new().with_part();
    p.ok(&["part", "create", "q"]);
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    frames(&mut ws, |ws| ws.idle() && ws.part("q").is_some());
    ws.set_focus(Some("p".into()));
    frames(&mut ws, |ws| ws.model.focus.as_deref() == Some("p"));
    p.ok(&["daemon", "stop"]);
    frames(&mut ws, |ws| ws.lost);
    frames(&mut ws, |ws| {
        !ws.lost
            && ws.idle()
            && ws
                .session
                .people
                .get(ws.me())
                .is_some_and(|m| m.focus.as_deref() == Some("p"))
    });
    assert_eq!(ws.model.focus.as_deref(), Some("p"));
    assert_eq!(p.ok(&["focus"])["focus"], "p");
}

/// Design 1838: a window in X-ray is still when its daemon comes back,
/// and the new session knows.
#[test]
fn a_reconnected_window_stays_in_xray() {
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    frames(&mut ws, |ws| ws.idle());
    ws.set_xray(true);
    frames(&mut ws, |ws| ws.idle());
    p.ok(&["daemon", "stop"]);
    frames(&mut ws, |ws| ws.lost);
    frames(&mut ws, |ws| {
        !ws.lost && ws.idle() && ws.session.people.get(ws.me()).is_some_and(|m| m.xray)
    });
    assert!(ws.model.xray);
}

/// #2666: announcements are numbered from the daemon's start, so a new
/// daemon's numbers are lower than those the window heard before: none of
/// them is taken for an older one.
#[test]
fn a_new_daemons_low_numbers_are_heard() {
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    frames(&mut ws, |ws| ws.idle());
    let seq = |ws: &Workspace| ws.session.people.get(ws.me()).unwrap().seq;
    for i in 0..40 {
        ws.set_xray(i % 2 == 0);
        frames(&mut ws, |ws| ws.idle());
    }
    let before = seq(&ws);
    assert!(before >= 40, "{before}");
    p.ok(&["daemon", "stop"]);
    frames(&mut ws, |ws| ws.lost);
    frames(&mut ws, |ws| !ws.lost && ws.idle());
    // An agent's change to the window, told by a notification alone.
    p.ok(&["xray", "on"]);
    frames(&mut ws, |ws| ws.model.xray);
    p.ok(&["xray", "off"]);
    frames(&mut ws, |ws| !ws.model.xray);
    // The window's own, by its answer.
    ws.set_xray(true);
    frames(&mut ws, |ws| ws.idle() && ws.model.xray);
    assert!(ws.session.people.get(ws.me()).unwrap().xray);
    // Another participant's, whichever of the old session's IDs it has.
    p.ok(&["status", "looking"]);
    frames(&mut ws, |ws| {
        (ws.session.people.others(ws.me()))
            .any(|p| p.status.as_ref().is_some_and(|s| s.0 == "looking"))
    });
    let after = seq(&ws);
    assert!(0 < after && after < before, "{after} against {before}");
}

/// #2281: the new daemon lists the part at the revision the window has
/// loaded, so nothing asked for its meshes again: blank for good. `end`
/// ends the daemon with the window's requests unanswered.
fn lost_meshes_come_back(end: impl Fn(&Project)) {
    // The display quality is every project's here: one test at a time.
    static QUALITY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = QUALITY.lock().unwrap_or_else(|e| e.into_inner());
    let p = Project::new().with_sketch();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let drawn = |ws: &Workspace| (ws.model.meshes.len(), ws.model.sketches.len());
    p.ok(&["config", "set", "display.quality", "normal"]);
    frames(&mut ws, |ws| ws.idle() && ws.model.meshes.len() == 1);
    let before = drawn(&ws);
    assert!(before.1 > 0);
    // Another display quality: the window drops what it draws and asks for
    // it all again, of a daemon that is gone by then.
    p.ok(&["config", "set", "display.quality", "fine"]);
    p.ok(&["part", "list"]);
    end(&p);
    frames(&mut ws, |ws| ws.lost);
    assert!(ws.part("p").is_some());
    assert_eq!(drawn(&ws), (0, 0), "the requests were answered after all");
    frames(&mut ws, |ws| !ws.lost && ws.idle());
    assert_eq!(drawn(&ws), before);
    assert!(ws.model.asked.is_empty());
}

#[test]
fn meshes_asked_for_as_the_daemon_went_are_asked_for_again() {
    lost_meshes_come_back(|p| {
        p.ok(&["daemon", "stop"]);
    });
}

#[cfg(unix)]
#[test]
fn meshes_asked_for_as_the_daemon_was_killed_are_asked_for_again() {
    lost_meshes_come_back(|p| {
        let pid = p.ok(&["daemon", "status"])["pid"].as_u64().unwrap();
        let kill = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
        assert!(kill.unwrap().success());
    });
}
