//! Opening something the window hasn't loaded (#2403), in a project past
//! `LOAD_WHOLE` parts, against a real daemon: what was open stays drawn
//! and named until the new one is in, so that the picture is never of one
//! thing and the name of another.

mod common;

use common::{Project, ryucad};
use ryucad_app::core::workspace::{LOAD_WHOLE, Workspace};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(120);

/// `lamp` places `head` and `arm`, each a `bulb`; and as many empty parts
/// as make the window load only what it shows.
fn lamp() -> Project {
    let p = Project::named("lamp");
    p.ok(&["part", "create", "bulb"]);
    p.ok(&[
        "feature",
        "add",
        "bulb",
        "sphere",
        "--id",
        "glass",
        "--param",
        "radius=20",
    ]);
    for (asm, places) in [
        ("head", &["bulb"][..]),
        ("arm", &["bulb"]),
        ("lamp", &["head", "arm"]),
    ] {
        p.ok(&["part", "create", asm, "--assembly"]);
        for of in places {
            p.ok(&["feature", "add", asm, "instance", "--id", of, "--of", of]);
        }
    }
    p.ok(&["part", "create", "pad"]);
    let parts = p.root.join("parts");
    for i in 0..LOAD_WHOLE {
        let copy = parts.join(format!("pad-{i:03}"));
        std::fs::create_dir(&copy).unwrap();
        assert!(common::copy_project(&parts.join("pad"), &copy) > 0);
    }
    p
}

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
    let p = lamp();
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
    let p = lamp();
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
