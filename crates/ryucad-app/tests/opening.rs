//! Opening something the window hasn't loaded (#2403), in a project past
//! `LOAD_WHOLE` parts, against a real daemon: what was open stays drawn
//! and named until the new one is in, so that the picture is never of one
//! thing and the name of another.

mod common;

use common::{Project, ryucad};
use ryucad_app::core::workspace::opening::{Step, Strip};
use ryucad_app::core::workspace::{LOAD_WHOLE, Workspace};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(120);

fn window(p: &Project) -> Workspace {
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.part("lamp").is_some()));
    assert!(ws.model.listed.len() > LOAD_WHOLE);
    assert_eq!(ws.model.shown(), ["lamp"]);
    assert!(ws.part("head").is_none(), "loaded as its row opens");
    ws
}

/// Waits until `name` is open, and answers every name the window had for
/// what it drew on the way.
fn until_open(ws: &mut Workspace, name: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    assert!(ws.wait_until(WAIT, |ws| {
        names.insert(ws.model.open_name().unwrap().to_owned());
        ws.idle() && ws.model.open_name() == Some(name)
    }));
    names
}

#[test]
fn what_was_open_stays_until_the_new_one_is_in() {
    let p = common::lamp(LOAD_WHOLE);
    let mut ws = window(&p);
    let two = |a: &str, b: &str| BTreeSet::from([a.to_owned(), b.to_owned()]);
    // From one part not loaded to another: never the whole project between.
    p.ok(&["focus", "head"]);
    assert_eq!(until_open(&mut ws, "head"), two("lamp", "head"));
    p.ok(&["focus", "arm"]);
    assert_eq!(until_open(&mut ws, "arm"), two("head", "arm"));
    assert_eq!(ws.model.opening, None);
    // Two at once: the second is what opens.
    ws.set_focus(Some("pad-000".into()));
    ws.set_focus(Some("pad-001".into()));
    assert_eq!(until_open(&mut ws, "pad-001"), two("arm", "pad-001"));
    assert_eq!(p.ok(&["focus"])["focus"], "pad-001");
}

#[test]
fn an_open_part_that_goes_says_so() {
    let p = common::lamp(LOAD_WHOLE);
    let mut ws = window(&p);
    ws.set_focus(Some("pad-007".into()));
    until_open(&mut ws, "pad-007");
    assert_eq!(ws.model.gone, None);
    p.ok(&["part", "delete", "pad-007"]);
    assert!(ws.wait_until(WAIT, |ws| ws.model.gone.is_some()));
    assert_eq!(ws.model.gone.as_deref(), Some("pad-007"));
    assert_eq!(ws.model.open_name(), Some("lamp"));
    // Opening something ends it.
    ws.set_focus(Some("head".into()));
    until_open(&mut ws, "head");
    assert_eq!(ws.model.gone, None);
}

/// A window on a lamp small enough to load whole.
fn small(p: &Project) -> Workspace {
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.model.parts.len() == 5));
    ws
}

fn opens(ws: &mut Workspace, name: &str) -> Strip {
    until_open(ws, name);
    ws.strip()
}

fn asks(ws: &mut Workspace, part: &str) -> Strip {
    ws.open_part(Some(part.into()), None);
    opens(ws, part)
}

fn go(part: &str) -> Step {
    Step::Go {
        part: part.into(),
        assembly: true,
    }
}

fn used_twice() -> Step {
    Step::Pick {
        label: "used in 2 places".into(),
        from: vec!["arm".into(), "head".into()],
    }
}

#[test]
fn the_strip_names_what_is_open() {
    let p = common::lamp(0);
    let mut ws = small(&p);
    // The project's one top assembly is what the whole project shows.
    let s = ws.strip();
    assert_eq!((&*s.name, &*s.note), ("lamp", "top assembly"));
    assert_eq!((s.steps.len(), s.assembly, s.whole), (0, Some(true), true));
    assert_eq!((s.back, s.recent.len()), (None, 0));
    let s = asks(&mut ws, "head");
    assert_eq!((&s.steps[..], &*s.note), (&[go("lamp")][..], ""));
    assert_eq!((s.whole, s.back.as_deref()), (false, Some("lamp")));
    let s = asks(&mut ws, "bulb");
    assert_eq!(s.steps, [go("lamp"), used_twice()]);
    assert_eq!(s.assembly, Some(false));
    let s = asks(&mut ws, "pad");
    assert_eq!((s.steps.len(), &*s.note), (0, "not used anywhere"));
    let recent: Vec<(&str, &str)> = (s.recent.iter()).map(|b| (&*b.name, &*b.note)).collect();
    assert_eq!(
        recent,
        [("bulb", ""), ("head", "in lamp"), ("lamp", "top assembly")]
    );
    // What uses it now is said without asking.
    p.ok(&[
        "feature", "add", "arm", "instance", "--id", "pad", "--of", "pad",
    ]);
    assert!(ws.wait_until(WAIT, |ws| ws.strip().steps.len() == 2));
    assert_eq!(ws.strip().steps, [go("lamp"), go("arm")]);
    // With two top assemblies the whole project is neither.
    p.ok(&["part", "create", "stand", "--assembly"]);
    ws.open_part(None, None);
    let s = opens(&mut ws, "Whole project");
    assert_eq!(&*s.note, "2 top assemblies, see Tree");
    assert_eq!((s.assembly, s.whole), (None, true));
}

#[test]
fn a_part_used_in_two_assemblies_offers_both() {
    let p = common::lamp(0);
    let mut ws = small(&p);
    let s = asks(&mut ws, "bulb");
    ws.open_step(&s, 1, 1);
    let s = opens(&mut ws, "head");
    assert_eq!(s.steps, [go("lamp")]);
    // From where the window knows the way, it names it.
    ws.open_part(
        Some("bulb".into()),
        Some(vec!["lamp".into(), "head".into()]),
    );
    let s = opens(&mut ws, "bulb");
    assert_eq!(s.steps, [go("lamp"), go("head")]);
    ws.open_step(&s, 1, 0);
    assert_eq!(opens(&mut ws, "head").steps, [go("lamp")]);
    // Back is to the bulb by the way it was come to.
    ws.go_back();
    assert_eq!(opens(&mut ws, "bulb").steps, [go("lamp"), go("head")]);
}

#[test]
fn an_agents_openings_are_told_and_one_back_undoes_them() {
    let p = common::lamp(0);
    let mut ws = small(&p);
    asks(&mut ws, "arm");
    assert_eq!(ws.opening.told, None, "the person's own");
    for part in ["head", "bulb", "pad"] {
        p.ok(&["--as", "scout", "focus", part]);
        opens(&mut ws, part);
        assert_eq!(ws.opening.told.as_ref().unwrap().name, "scout");
    }
    assert_eq!(ws.strip().back.as_deref(), Some("arm"));
    ws.go_back();
    let s = opens(&mut ws, "arm");
    assert_eq!(ws.opening.told, None);
    assert_eq!(s.back.as_deref(), Some("lamp"));
    assert_eq!(s.recent[0].note, "opened by scout");
    // Closed by hand, and by opening something.
    p.ok(&["--as", "scout", "focus", "head"]);
    opens(&mut ws, "head");
    ws.close_told();
    assert_eq!(ws.opening.told, None);
    p.ok(&["--as", "scout", "focus", "pad"]);
    opens(&mut ws, "pad");
    assert!(ws.opening.told.is_some());
    asks(&mut ws, "arm");
    assert_eq!(ws.opening.told, None);
}

#[test]
fn a_window_that_comes_back_is_told_of_no_opening() {
    let p = common::lamp(0);
    let mut ws = small(&p);
    asks(&mut ws, "head");
    p.ok(&["daemon", "stop"]);
    let t = std::time::Instant::now();
    let mut lost = false;
    while !lost || ws.lost || !ws.idle() {
        assert!(t.elapsed() < WAIT, "timed out");
        ws.pump();
        ws.tick(std::time::Instant::now());
        lost |= ws.lost;
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(opens(&mut ws, "head").back.as_deref(), Some("lamp"));
    assert_eq!(ws.opening.told, None);
    assert_eq!(p.ok(&["focus"])["focus"], "head");
}
